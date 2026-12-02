//! Explicit additive access path for channel-filtered Activity pages.

use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

use super::{activity_indexes, index_inventory, Result};

pub(super) const ID: &str = "am-activity-channel-index-v1";
pub(in crate::store) const INDEX: &str = "activity_channel_recorded_at_id_desc";
pub(in crate::store) const FIELD: &str = "record.detail.activity_channel";
const COLLECTION: &str = "activity";

pub(super) fn checksum() -> String {
    format!(
        "{:x}",
        Sha256::digest(include_bytes!("activity_channel_index.rs"))
    )
}

pub(super) fn index() -> Document {
    doc! {"name":INDEX,"key":{FIELD:1,"recorded_at":-1,"_id":-1}}
}

pub(in crate::store) fn ready(existing: &[Document]) -> Result<bool> {
    Ok(index_inventory::strict_missing(existing, &index())?.is_empty())
}

pub(super) async fn inspect(database: &Database) -> Result<Vec<Document>> {
    index_inventory::strict_pending(database, COLLECTION, &index()).await
}

pub(super) async fn create(database: &Database, requested: Document) -> Result<bool> {
    let desired = index();
    if !ready(std::slice::from_ref(&requested))? || requested.len() != desired.len() {
        return Err("unreviewed Activity channel index request");
    }
    activity_indexes::create(database, requested).await
}
