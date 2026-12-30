//! Observe the bounded driver reply before selecting a pending index.

use mongodb::{bson::Document, Database};

use super::{entries, read_if_present, strict_missing};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observed_spec.rs");

type Result<T> = std::result::Result<T, &'static str>;

// formal: core — Forward observed inventory and require a present collection. | Async MongoDB boundary | Preserve the driver or observer refusal before mapping an absent collection. | index_inventory::observed::required_index_inventory
pub async fn strict_pending(
    database: &Database,
    collection: &str,
    desired: &Document,
    observe: impl FnOnce(&Document) -> Result<()>,
) -> Result<Vec<Document>> {
    required_index_inventory(
        strict_pending_if_present(database, collection, desired, observe).await?,
    )
}

// formal: blocked — Use the MongoDB reply rule in read_if_present, then observe its original BSON once before read_entries and strict_index. | topology_query::index_inventory_observes_before_decoding
pub async fn strict_pending_if_present(
    database: &Database,
    collection: &str,
    desired: &Document,
    observe: impl FnOnce(&Document) -> Result<()>,
) -> Result<Option<Vec<Document>>> {
    let Some(response) = read_if_present(database, collection).await? else {
        return Ok(None);
    };
    observe(&response)?;
    strict_missing(&entries(&response)?, desired).map(Some)
}

/// Require the result of an existing collection inventory and preserve its value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_index_inventory_rule(inventory, result)))]
pub fn required_index_inventory<T>(inventory: Option<T>) -> Result<T> {
    match inventory {
        Some(value) => Ok(value),
        None => Err("Query index inventory unavailable"),
    }
}
