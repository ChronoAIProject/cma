//! Admission decisions for a native pool list page.

use super::claim_inventory_policy::{
    inventory_next_page, inventory_registered_identity, inventory_token_length, InventoryPageError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("management_inventory_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_identity_rule(name_inserted, uid_inserted, count, result)))]
pub fn pool_inventory_register_identity(
    name_inserted: bool,
    uid_inserted: Option<bool>,
    count: usize,
) -> Result<(), InventoryPageError> {
    inventory_registered_identity(name_inserted && matches!(uid_inserted, Some(true)), count)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_page_rule(cursor_bytes, inserted, page_number, result)))]
pub fn pool_inventory_next_page(
    cursor_bytes: usize,
    inserted: Option<bool>,
    page_number: usize,
) -> Result<(), InventoryPageError> {
    inventory_next_page(
        inventory_token_length(cursor_bytes) && matches!(inserted, Some(true)),
        page_number,
    )
}
