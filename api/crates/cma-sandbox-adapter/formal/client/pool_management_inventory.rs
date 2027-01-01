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

}
