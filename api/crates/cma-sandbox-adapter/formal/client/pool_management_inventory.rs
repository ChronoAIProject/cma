use cma_sandbox_adapter::{
    claim_inventory_policy::InventoryPageError,
    management_inventory_policy::*,
};
use vstd::prelude::*;

verus! {

pub fn native_pool_inventory_checks_both_identity_sets_before_the_limit() {
    let exact = pool_inventory_register_identity(true, Some(true), 10_000);
    let excess = pool_inventory_register_identity(true, Some(true), 10_001);
    let repeated_name = pool_inventory_register_identity(false, Some(true), 10_001);
    let repeated_uid = pool_inventory_register_identity(true, Some(false), 10_001);
    let not_inserted = pool_inventory_register_identity(true, None, 10_001);
    assert(exact == Ok(()) && excess == Err(InventoryPageError::IdentityLimit) && repeated_name == Err(InventoryPageError::RepeatedIdentity) && repeated_uid == Err(InventoryPageError::RepeatedIdentity) && not_inserted == Err(InventoryPageError::RepeatedIdentity)); // checks pool_inventory_identity_rule with pool_management_inventory::native_pool_inventory_checks_both_identity_sets_before_the_limit in pool_management_inventory::inventory_identity_and_cursor_refusals_keep_their_priority
}

pub fn native_pool_inventory_checks_cursor_before_page_limit() {
    let exact = pool_inventory_next_page(16_384, Some(true), 99);
    let final_page = pool_inventory_next_page(16_384, Some(true), 100);
    let oversized = pool_inventory_next_page(16_385, Some(true), 100);
    let repeated = pool_inventory_next_page(16_384, Some(false), 100);
    let skipped = pool_inventory_next_page(1, None, 1);
    assert(exact == Ok(()) && final_page == Err(InventoryPageError::PageLimit) && oversized == Err(InventoryPageError::ContinuationDidNotAdvance) && repeated == Err(InventoryPageError::ContinuationDidNotAdvance) && skipped == Err(InventoryPageError::ContinuationDidNotAdvance)); // checks pool_inventory_page_rule with pool_management_inventory::native_pool_inventory_checks_cursor_before_page_limit in pool_management_inventory::inventory_identity_and_cursor_refusals_keep_their_priority
}

pub fn pool_inventory_uses_the_original_cache_before_the_zero_list_gate() {
    let cached = pool_inventory_source(Some(8u32), true);
    let cached_without_gate = pool_inventory_source(Some(7u32), false);
    let waiting = pool_inventory_source::<u32>(None, true);
    let live = pool_inventory_source::<u32>(None, false);
    assert(cached == PoolInventorySource::Cached(8) && cached_without_gate == PoolInventorySource::Cached(7) && waiting == PoolInventorySource::WaitForCache && live == PoolInventorySource::List); // checks pool_inventory_source_rule with pool_management_inventory::pool_inventory_uses_the_original_cache_before_the_zero_list_gate in pool_management_inventory::inventory_source_prefers_the_exact_cache
}

pub fn pool_inventory_reads_the_definition_only_while_the_pool_is_live() {
    let live = pool_inventory_reads_definition(false);
    let terminating = pool_inventory_reads_definition(true);
    assert(live && !terminating); // checks pool_inventory_read_definition_rule with pool_management_inventory::pool_inventory_reads_the_definition_only_while_the_pool_is_live in pool_management_inventory::inventory_discovery_preserves_skip_and_provider_order
}

pub fn pool_inventory_preserves_include_skip_and_provider_payloads() {
    let included = pool_inventory_row::<u32, u32, u32>(Ok(Ok(8)));
    let skipped = pool_inventory_row::<u32, u32, u32>(Ok(Err(17)));
    let provider = pool_inventory_row::<u32, u32, u32>(Err(429));
    assert(included == Ok(PoolInventoryRow::Include(8)) && skipped == Ok(PoolInventoryRow::Skip(17)) && provider == Err(429)); // checks pool_inventory_row_rule with pool_management_inventory::pool_inventory_preserves_include_skip_and_provider_payloads in pool_management_inventory::inventory_discovery_preserves_skip_and_provider_order
}

pub fn pool_inventory_preparation_keeps_the_rendered_tuple_or_original_error() {
    let prepared = pool_inventory_prepared::<(u32, u32), u32, u32>(Ok((4, 9)));
    let invalid = pool_inventory_prepared::<(u32, u32), u32, u32>(Err(12));
    assert(prepared == Ok((4, 9)) && invalid == Err(PoolInventoryRow::Invalid(12))); // checks pool_inventory_prepared_rule with pool_management_inventory::pool_inventory_preparation_keeps_the_rendered_tuple_or_original_error in pool_management_inventory::inventory_discovery_preserves_skip_and_provider_order
}

}
