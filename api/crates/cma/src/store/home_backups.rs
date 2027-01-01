//! The Home Backup store of this application. It opens only on a prepared schema.
use cma_core_store::home_backups::codec;
pub(crate) use cma_core_store::home_backups::store::MongoHomeBackupStore;
pub use cma_ops::catalog_projection_rules::{BACKUPS_COLLECTION, SCHEDULES_COLLECTION};
#[cfg(test)]
use codec::{backup_document, read_backup, read_schedule, schedule_document};
#[cfg(test)]
use futures_util::TryStreamExt;
#[cfg(test)]
use layer2_core::sandbox::home_backup::*;
#[cfg(test)]
use mongodb::bson::{doc, Document};
use mongodb::Client;

pub(crate) mod evidence_export;
pub(in crate::store) mod schema_v1;
#[cfg(test)]
mod tests;

pub(crate) async fn open(
    client: &Client,
    database: &str,
) -> Result<MongoHomeBackupStore, layer2_core::StoreError> {
    let db = client.database(database);
    schema_v1::require_prepared(&db).await?;
    Ok(MongoHomeBackupStore::new(
        &db,
        super::sandboxes::read_sandbox,
    ))
}
