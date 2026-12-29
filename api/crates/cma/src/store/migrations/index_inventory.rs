//! Bounded inventory for an exact reviewed, additive index.

use mongodb::{bson::Document, Database};

use super::Result;
pub(in crate::store) use cma_kit_mongo::index_inventory::entries;
pub(super) use cma_kit_mongo::index_inventory::strict_missing;

pub(super) async fn strict_pending(
    database: &Database,
    collection: &str,
    desired: &Document,
) -> Result<Vec<Document>> {
    strict_pending_if_present(database, collection, desired)
        .await?
        .ok_or("Query index inventory unavailable")
}

pub(in crate::store) async fn strict_pending_if_present(
    database: &Database,
    collection: &str,
    desired: &Document,
) -> Result<Option<Vec<Document>>> {
    let Some(response) =
        cma_kit_mongo::index_inventory::read_if_present(database, collection).await?
    else {
        return Ok(None);
    };
    crate::store::agent_log_segments::capture::preview_budget::catalog_response(&response)?;
    strict_missing(&entries(&response)?, desired).map(Some)
}
