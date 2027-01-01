use cma_usage::inventory_snapshot_rules::*;
use vstd::prelude::*;

verus! {

pub fn simple_collation_orders_the_first_unequal_byte_and_refuses_duplicates() {
    let ascii: &[u8] = &[0x7f];
    let utf8: &[u8] = &[0xc3, 0xa9];
    let a: &[u8] = &[b'a'];
    let ab: &[u8] = &[b'a', b'b'];
    let b: &[u8] = &[b'b'];
    assert(ascii@[0] == 0x7f && utf8@[0] == 0xc3);
    assert(inventory_first_difference(ascii@, utf8@, 0));
    assert(inventory_equal_prefix(a@, ab@, 1));
    let lower = inventory_key_precedes(ascii, utf8);
    let prefix = inventory_key_precedes(a, ab);
    let equal = inventory_key_precedes(a, a);
    let reverse = inventory_key_precedes(b, ab);
    assert(lower && prefix && !equal && !reverse); // checks inventory_key_order_rule as inventory_key_order with inventory_snapshot_client::simple_collation_orders_the_first_unequal_byte_and_refuses_duplicates in inventory_snapshot_boundary::inventory_cursor_refuses_the_wrong_namespace_or_a_nonincreasing_key
}

pub fn inventory_accepts_only_turn_keys_in_strict_scan_order() {
    let base: &[u8] = &[b't', b'u', b'r', b'n', b':'];
    let with_suffix: &[u8] = &[b't', b'u', b'r', b'n', b':', b'a'];
    assert(inventory_equal_prefix(base@, with_suffix@, 5));
    let first = inventory_turn_key_allowed(base, None);
    let next = inventory_turn_key_allowed(with_suffix, Some(base));
    let equal = inventory_turn_key_allowed(with_suffix, Some(with_suffix));
    let foreign = inventory_turn_key_allowed(&[b't', b'u', b'r', b'n', b';'], None);
    let short = inventory_turn_key_allowed(&[b't', b'u', b'r', b'n'], None);
    assert(first && next && !equal && !foreign && !short); // checks inventory_turn_key_rule as inventory_turn_key with inventory_snapshot_client::inventory_accepts_only_turn_keys_in_strict_scan_order in inventory_snapshot_boundary::inventory_cursor_refuses_the_wrong_namespace_or_a_nonincreasing_key
}

pub fn inventory_never_decodes_a_missing_or_quarantined_row() {
    let absent = inventory_agent_source(false, true);
    let held = inventory_agent_source(true, true);
    let ready = inventory_agent_source(true, false);
    assert(absent is Missing && held is Quarantined && ready is Decode); // checks inventory_agent_source_rule as inventory_agent_source with inventory_snapshot_client::inventory_never_decodes_a_missing_or_quarantined_row in inventory_snapshot_boundary::inventory_agent_lookup_requires_an_unsettled_turn_and_respects_quarantine
}

pub fn only_an_unsettled_turn_looks_up_an_agent() {
    let settled = inventory_scan_row(true, 7);
    let unresolved = inventory_scan_row(false, usize::MAX);
    let overflow = inventory_scan_row(true, usize::MAX);
    assert((settled matches InventoryScanRow::Settled(count) && count == 8) && unresolved is ReadAgent && overflow is Limit); // checks inventory_scan_row_rule as inventory_scan_row with inventory_snapshot_client::only_an_unsettled_turn_looks_up_an_agent in inventory_snapshot_boundary::inventory_agent_lookup_requires_an_unsettled_turn_and_respects_quarantine
}

pub fn only_unsigned_numbers_keep_their_exact_integer_value() {
    let exact = inventory_decimal_number(Some(u64::MAX));
    let damaged = inventory_decimal_number(None);
    assert((exact matches Ok(units) && units == u64::MAX) && damaged is Err); // checks inventory_decimal_number_rule as inventory_decimal_number with inventory_snapshot_client::only_unsigned_numbers_keep_their_exact_integer_value in inventory_snapshot_boundary::inventory_decimal_preserves_the_maximum_unsigned_value
}

}
