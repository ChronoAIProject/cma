//! Read a complete deployment inventory from the legacy Kubernetes list endpoint.

use std::{collections::BTreeSet, future::Future};

use futures_util::{stream, StreamExt};
use kube::{
    api::{DynamicObject, ListParams},
    Api, ResourceExt,
};

use super::{
    claim_inventory_policy::{
        inventory_continuation, inventory_snapshot_version, inventory_token_length,
        InventoryPageError,
    },
    management_inventory_policy::{pool_inventory_next_page, pool_inventory_register_identity},
    OWNER_LABEL,
};

pub const INVENTORY_DISCOVERY_CONCURRENCY: usize = 16;

#[derive(Debug)]
pub enum PoolInventoryError<E> {
    Provider(kube::Error),
    Discovery(E),
    Page(InventoryPageError),
}

// formal: blocked — Read every pool on the original deployment's snapshot. | Kubernetes Api::list, BTreeSet and bounded concurrent discovery | Check the page snapshot and both identity sets before discovery, and check the original continuation after discovery. | pool_management_inventory::inventory_preserves_optional_uids_and_the_order_of_page_effects
pub async fn list_pool_inventory<S, E, F>(
    pools: &Api<DynamicObject>,
    deployment: &str,
    mut discover: impl FnMut(DynamicObject) -> F,
) -> Result<Vec<S>, PoolInventoryError<E>>
where
    F: Future<Output = Result<Option<S>, E>>,
{
    let mut params = ListParams::default()
        .labels(&format!("{OWNER_LABEL}={deployment}"))
        .limit(100);
    let mut cursors = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut uids = BTreeSet::new();
    let mut version: Option<String> = None;
    let mut page_number = 1;
    let mut result = Vec::new();
    loop {
        let page = pools
            .list(&params)
            .await
            .map_err(PoolInventoryError::Provider)?;
        inventory_snapshot_version(
            version.as_deref(),
            page.metadata.resource_version.as_deref(),
        )
        .map_err(PoolInventoryError::Page)?;
        version = page.metadata.resource_version;

        for pool in &page.items {
            let name_inserted = names.insert(pool.name_any());
            let uid_inserted = name_inserted.then(|| uids.insert(pool.uid()));
            pool_inventory_register_identity(name_inserted, uid_inserted, names.len())
                .map_err(PoolInventoryError::Page)?;
        }

        let mut discovered = stream::iter(page.items)
            .map(&mut discover)
            .buffer_unordered(INVENTORY_DISCOVERY_CONCURRENCY);
        while let Some(item) = discovered.next().await {
            if let Some(status) = item.map_err(PoolInventoryError::Discovery)? {
                result.push(status);
            }
        }

        let Some(cursor) = inventory_continuation(page.metadata.continue_.as_deref()) else {
            return Ok(result);
        };
        let cursor_bytes = cursor.len();
        let inserted =
            inventory_token_length(cursor_bytes).then(|| cursors.insert(cursor.to_owned()));
        pool_inventory_next_page(cursor_bytes, inserted, page_number)
            .map_err(PoolInventoryError::Page)?;
        params = params.continue_token(cursor);
        page_number += 1;
    }
}
