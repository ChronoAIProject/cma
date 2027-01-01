//! CMA startup and fixture wiring for the Core Store colour palette.

use layer2_core::StoreError;
use mongodb::Database;

use super::schema;
pub(super) use cma_core_store::sandbox_colors::COLLECTION;

pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
    schema::ensure_collections(database, &[COLLECTION]).await
}

#[cfg(test)]
pub(crate) async fn open(database: &Database) -> Result<cma_core_store::CoreStore, StoreError> {
    prepare_schema(database).await?;
    Ok(cma_core_store::CoreStore::new(database.clone()))
}
