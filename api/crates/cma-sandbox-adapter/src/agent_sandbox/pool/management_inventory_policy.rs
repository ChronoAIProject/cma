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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum PoolInventorySource<C> {
    Cached(C),
    WaitForCache,
    List,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_source_rule(cache, zero_list, result)))]
pub fn pool_inventory_source<C>(cache: Option<C>, zero_list: bool) -> PoolInventorySource<C> {
    match cache {
        Some(cache) => PoolInventorySource::Cached(cache),
        None if zero_list => PoolInventorySource::WaitForCache,
        None => PoolInventorySource::List,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_read_definition_rule(deleting, result)))]
pub fn pool_inventory_reads_definition(deleting: bool) -> bool {
    !deleting
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum PoolInventoryRow<S, E> {
    Terminating,
    Invalid(E),
    Include(S),
    Skip(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_row_rule(observed, result)))]
pub fn pool_inventory_row<S, E, P>(
    observed: Result<Result<S, E>, P>,
) -> Result<PoolInventoryRow<S, E>, P> {
    match observed {
        Ok(Ok(status)) => Ok(PoolInventoryRow::Include(status)),
        Ok(Err(error)) => Ok(PoolInventoryRow::Skip(error)),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_inventory_prepared_rule(prepared, result)))]
pub fn pool_inventory_prepared<T, S, E>(
    prepared: Result<T, E>,
) -> Result<T, PoolInventoryRow<S, E>> {
    match prepared {
        Ok(definition) => Ok(definition),
        Err(error) => Err(PoolInventoryRow::Invalid(error)),
    }
}
