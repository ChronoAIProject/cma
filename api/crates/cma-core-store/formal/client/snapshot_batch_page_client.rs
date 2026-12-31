use cma_core_store::snapshot_batch_page::rules::*;
use cma_core_store::snapshot_batched_children::rules::ChildEnvelope;
use vstd::prelude::*;

verus! {
    pub fn joined_tags_distinguish_roots_and_large_children() {
        let root = page_envelope("sandbox");
        let large = page_envelope("oversized");
        let unknown = page_envelope("Sandbox");
        assert(root is Sandbox && (large matches PageEnvelope::Child(ChildEnvelope::Oversized)) && (unknown matches PageEnvelope::Child(ChildEnvelope::Unknown))); // checks page_envelope_rule as snapshot-batch-page-envelope with snapshot_batch_page_client::joined_tags_distinguish_roots_and_large_children in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
    }

    pub fn joined_cursor_batch_scales_without_overflow() {
        let normal = union_batch_size(200);
        let last = union_batch_size(268_435_451);
        let over = union_batch_size(268_435_452);
        assert(normal == Some(3_264u32) && last == Some(4_294_967_280u32) && over is None); // checks union_batch_size_rule as snapshot-batch-page-cursor with snapshot_batch_page_client::joined_cursor_batch_scales_without_overflow in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
    }

    pub fn owner_inventory_overfetches_one_and_uses_a_larger_cursor_batch() {
        let last = inventory_window(200, 200);
        let invalid = inventory_window(201, 200);
        assert((last matches Some(window) && window.query_limit == 201 && window.cursor_batch == 202) && invalid is None); // checks inventory_window_rule as snapshot-batch-page-window with snapshot_batch_page_client::owner_inventory_overfetches_one_and_uses_a_larger_cursor_batch in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
        let exact = inventory_has_next(200, 200);
        let more = inventory_has_next(201, 200);
        assert(!exact && more); // checks inventory_continuation_rule as snapshot-batch-page-continuation with snapshot_batch_page_client::owner_inventory_overfetches_one_and_uses_a_larger_cursor_batch in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
    }

    pub fn only_selected_mongo_command_replies_request_size_fallback() {
        let allowed = uses_bson_size_fallback(Some(10334));
        let other = uses_bson_size_fallback(Some(10335));
        let absent = uses_bson_size_fallback(None);
        assert(allowed && !other && !absent); // checks bson_size_fallback_rule as snapshot-batch-page-size with snapshot_batch_page_client::only_selected_mongo_command_replies_request_size_fallback in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
    }

    pub fn only_a_stored_parent_has_children_to_read() {
        let none = children_are_read(0);
        let one = children_are_read(1);
        assert(!none && one); // checks children_read_rule as snapshot-batch-page-children with snapshot_batch_page_client::only_a_stored_parent_has_children_to_read in snapshot_batch_page::joined_hierarchy_page_keeps_bounds_and_fallback
    }
}
