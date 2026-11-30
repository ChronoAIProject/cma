use super::{index_inventory, Result};
use crate::store::agent_commands::command_review::index;
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(super) const ID: &str = "am-command-owner-review-index-v1";

pub(super) fn checksum() -> String {
    let mut checksum = Sha256::new();
    checksum.update(include_bytes!("command_review_index.rs"));
    checksum.update(index().to_string());
    format!("{:x}", checksum.finalize())
}

pub(super) async fn inspect(database: &Database) -> Result<Vec<Document>> {
    index_inventory::strict_pending(database, "agent_commands", &index()).await
}

pub(super) async fn create(database: &Database, requested: Document) -> Result<bool> {
    if requested.len() != 3
        || !index_inventory::strict_missing(std::slice::from_ref(&requested), &index())?.is_empty()
    {
        return Err("unreviewed command review index request");
    }
    let result = database
        .run_command(doc! {
            "createIndexes": "agent_commands",
            "indexes": [requested],
            "maxTimeMS": 10_000,
            "writeConcern": {"w": "majority", "wtimeout": 5_000},
        })
        .await
        .map_err(|_| "Command review index result uncertain; reconcile before retry")?;
    if result.contains_key("writeConcernError") {
        return Err("Command review index acknowledgement uncertain");
    }
    let count = |field| {
        result
            .get_i64(field)
            .or_else(|_| result.get_i32(field).map(i64::from))
            .map_err(|_| "Command review index count malformed")
    };
    let (before, after) = (count("numIndexesBefore")?, count("numIndexesAfter")?);
    if before < 0 || after < before || before.checked_add(1).is_none_or(|max| after > max) {
        return Err("Command review index count inconsistent");
    }
    Ok(after > before)
}
