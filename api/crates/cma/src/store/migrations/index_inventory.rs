//! Bounded inventory for an exact reviewed, additive index.

use mongodb::{
    bson::{doc, Document},
    Database,
};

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
    let response = database
        .run_command(doc! {
            "listIndexes": collection,
            "cursor": {"batchSize": 64},
            "maxTimeMS": 5000_i32,
        })
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) if matches!(&*error.kind, mongodb::error::ErrorKind::Command(command) if command.code == 26) =>
        {
            return Ok(None);
        }
        Err(_) => return Err("Query index inventory unavailable"),
    };
    crate::store::agent_log_segments::capture::preview_budget::catalog_response(&response)?;
    strict_missing(&entries(&response)?, desired).map(Some)
}
