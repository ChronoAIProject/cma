use cma_ops::catalog_snapshot_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_catalog_snapshot_page_size(size: u32) {
    let observed = catalog_snapshot_page_size(size);
    assert((observed is Ok) == (size >= 1 && size <= 128)); // checks catalog_snapshot_page_size_rule with catalog_snapshot_client::check_catalog_snapshot_page_size in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
    let zero = catalog_snapshot_page_size(0);
    let last = catalog_snapshot_page_size(128);
    let over = catalog_snapshot_page_size(129);
    assert(zero is Err && (last matches Ok(value) && value == 128) && over is Err);
}

pub fn check_catalog_snapshot_collection() {
    proof { reveal_strlit("sandboxes"); reveal_strlit("other"); reveal_strlit("collection"); reveal_strlit("view"); }
    let uuid = 17usize;
    let retained = catalog_snapshot_collection("sandboxes", 1, Some("sandboxes"), Some("collection"), Some(&uuid));
    let other = catalog_snapshot_collection("sandboxes", 1, Some("other"), Some("collection"), Some(&uuid));
    let views = catalog_snapshot_collection("sandboxes", 1, Some("sandboxes"), Some("view"), Some(&uuid));
    let duplicate = catalog_snapshot_collection("sandboxes", 2, Some("sandboxes"), Some("collection"), Some(&uuid));
    assert((retained matches Ok(value) && *value == uuid) && other is Err && views is Err && duplicate is Err); // checks catalog_snapshot_collection_rule with catalog_snapshot_client::check_catalog_snapshot_collection in catalog_snapshot_boundary::catalog_snapshot_scope_keeps_the_original_collection_identity
    let missing = catalog_snapshot_collection("sandboxes", 1, Some("sandboxes"), Some("collection"), None::<&usize>);
    assert(missing matches Err(error) && error@ == "catalog_export_schema_unprepared"@);
}

pub fn check_catalog_snapshot_row_id() {
    proof { reveal_strlit(""); reveal_strlit("sandbox"); }
    let exact = catalog_snapshot_row_id(None, Some("sandbox"));
    let empty = catalog_snapshot_row_id(None, Some(""));
    let absent = catalog_snapshot_row_id(Some("sandbox"), None);
    assert((exact matches Ok(value) && value@ == "sandbox"@) && (empty matches Err(error) && error@ == "catalog_export_duplicate_or_unordered_identity"@) && (absent matches Err(error) && error@ == "catalog_export_invalid_identity"@)); // checks catalog_snapshot_row_id_rule with catalog_snapshot_client::check_catalog_snapshot_row_id in catalog_snapshot_boundary::catalog_snapshot_ids_keep_strict_binary_order
}

pub fn check_catalog_snapshot_page_charge() {
    let last = catalog_snapshot_page_charge(5, 2, 6);
    let over = catalog_snapshot_page_charge(6, 3, 6);
    assert(last == Ok((6usize, 3usize)) && (over matches Err(error) && error@ == "catalog_export_limit_exhausted"@)); // checks catalog_snapshot_page_charge_rule with catalog_snapshot_client::check_catalog_snapshot_page_charge in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
}

pub fn check_catalog_snapshot_row_charge() {
    let current = CatalogSnapshotBudget { rows: 7, source_bytes: 18, output_bytes: 13 };
    let limits = CatalogSnapshotBudget { rows: 8, source_bytes: 20, output_bytes: 16 };
    let last = catalog_snapshot_row_charge(current, limits, 2, 3);
    let over = catalog_snapshot_row_charge(current, limits, 3, 3);
    assert((last matches Ok(value) && value.rows == 8 && value.source_bytes == 20 && value.output_bytes == 16) && over is Err); // checks catalog_snapshot_row_charge_rule with catalog_snapshot_client::check_catalog_snapshot_row_charge in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
}

pub fn check_catalog_snapshot_same_scope() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let same = catalog_snapshot_same_scope("original", "original");
    let replaced = catalog_snapshot_same_scope("original", "replacement");
    assert(same is Ok && (replaced matches Err(error) && error@ == "catalog_export_scope_changed"@)); // checks catalog_snapshot_same_scope_rule with catalog_snapshot_client::check_catalog_snapshot_same_scope in catalog_snapshot_boundary::catalog_snapshot_scope_keeps_the_original_collection_identity
}

pub fn check_catalog_snapshot_size() {
    let last = catalog_snapshot_size(6, 6);
    let refused = catalog_snapshot_size(7, 6);
    assert(last is Ok && (refused matches Err(error) && error@ == "catalog_export_limit_exhausted"@)); // checks catalog_snapshot_size_rule with catalog_snapshot_client::check_catalog_snapshot_size in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
}

pub fn check_catalog_snapshot_defaults() {
    let limits = catalog_snapshot_defaults();
    assert(limits.page_size == 128 && limits.pages == 4096 && limits.rows == 100_000 && limits.source_bytes == 67_108_864 && limits.output_bytes == 16_777_216 && limits.timeout_seconds == 60); // checks catalog_snapshot_defaults_rule with catalog_snapshot_client::check_catalog_snapshot_defaults in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
}

pub fn check_catalog_snapshot_cursor() {
    let plan = catalog_snapshot_cursor();
    assert(plan.snapshot_session && plan.key@ == "_id"@ && plan.direction == 1 && plan.locale@ == "simple"@ && plan.hint@ == "_id_"@ && plan.cursor_seconds == 5 && plan.metadata_batch == 2 && plan.metadata_milliseconds == 5000); // checks catalog_snapshot_cursor_rule with catalog_snapshot_client::check_catalog_snapshot_cursor in catalog_snapshot_boundary::catalog_snapshot_cursor_remains_bound_to_the_original_index
}

pub fn check_catalog_snapshot_schema_reply() {
    let accepted = catalog_snapshot_schema_reply(Some(21u8));
    let refused = catalog_snapshot_schema_reply(None::<u8>);
    assert(accepted == Ok(21u8) && (refused matches Err(error) && error@ == "catalog_export_schema_unprepared"@)); // checks catalog_snapshot_schema_reply_rule with catalog_snapshot_client::check_catalog_snapshot_schema_reply in catalog_snapshot_boundary::catalog_snapshot_scope_keeps_the_original_collection_identity
}

pub fn check_catalog_snapshot_index() {
    let accepted = catalog_snapshot_index(Some(true));
    let absent = catalog_snapshot_index(Some(false));
    let unread = catalog_snapshot_index(None);
    assert(accepted is Ok && absent is Err && (unread matches Err(error) && error@ == "catalog_export_schema_unprepared"@)); // checks catalog_snapshot_index_rule with catalog_snapshot_client::check_catalog_snapshot_index in catalog_snapshot_boundary::catalog_snapshot_scope_keeps_the_original_collection_identity
}

pub fn check_catalog_snapshot_initial() {
    let initial = catalog_snapshot_initial();
    assert(initial.pages == 0 && initial.charges.rows == 0 && initial.charges.source_bytes == 0 && initial.charges.output_bytes == 0 && initial.predecessor is None); // checks catalog_snapshot_initial_rule with catalog_snapshot_client::check_catalog_snapshot_initial in catalog_snapshot_boundary::catalog_snapshot_limits_count_final_pages_and_actual_bytes
}

pub fn check_catalog_snapshot_cursor_item() {
    let observed = catalog_snapshot_cursor_item(Some(Ok::<u8, u8>(23)));
    let failed = catalog_snapshot_cursor_item(Some(Err::<u8, u8>(4)));
    let ended = catalog_snapshot_cursor_item(None::<Result<u8, u8>>);
    assert(observed == Ok(Some(23u8)) && ended == Ok(None) && (failed matches Err(error) && error@ == "catalog_export_read_failed"@)); // checks catalog_snapshot_cursor_item_rule with catalog_snapshot_client::check_catalog_snapshot_cursor_item in catalog_snapshot_boundary::catalog_snapshot_distinguishes_cursor_end_from_failure
}

pub fn check_catalog_snapshot_cut() {
    let observed = catalog_snapshot_cut(Some(5u8));
    let absent = catalog_snapshot_cut(None::<u8>);
    assert(observed == Ok(5u8) && (absent matches Err(error) && error@ == "catalog_export_snapshot_unavailable"@)); // checks catalog_snapshot_cut_rule with catalog_snapshot_client::check_catalog_snapshot_cut in catalog_snapshot_boundary::catalog_snapshot_distinguishes_cursor_end_from_failure
}
}
