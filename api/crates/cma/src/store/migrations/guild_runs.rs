//! Explicit additive schema for the work shares hold from Guild workspaces.
use super::Result;
use crate::store::schema::index_contract_v1::{inspect_collection, missing};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(in crate::store) use crate::store::guild_runs::COLLECTION;
pub(super) const ID: &str = "am-guild-runs-v1";
pub(super) const INDEX_COUNT: i64 = 3;

pub(super) fn checksum() -> String {
    let mut hash = Sha256::new();
    hash.update(ID);
    hash.update(include_bytes!("guild_runs.rs"));
    hash.update(include_bytes!("../schema/index_contract_v1.rs"));
    format!("{:x}", hash.finalize())
}

fn indexes() -> [Document; INDEX_COUNT as usize] {
    // A record is found by its share's id, which is the document's own,
    // the next one to work on by when it is due, and the one a workspace
    // speaks of by the workspace's id for the work. Every record carries
    // a deadline and is removed when it passes, whatever works on it.
    [
        doc! {"name":"guild_run_due","key":{"due_at":1}},
        doc! {"name":"guild_run_by_id","key":{"run_id":1}},
        doc! {"name":"guild_run_expiry","key":{"expire_at":1},"expireAfterSeconds":0},
    ]
}

pub(in crate::store) async fn inspect(
    database: &Database,
) -> Result<Vec<(&'static str, Document)>> {
    let existing = inspect_collection(database, COLLECTION)
        .await
        .map_err(<&str>::from)?
        .unwrap_or_default();
    let desired = indexes();
    if existing.iter().any(|actual| {
        actual.get_str("name").ok() != Some("_id_")
            && !desired
                .iter()
                .any(|wanted| wanted.get("name") == actual.get("name"))
    }) {
        return Err("guild run index drift");
    }
    let mut absent = Vec::new();
    for index in &desired {
        absent.extend(
            missing(&existing, index)?
                .into_iter()
                .map(|index| (COLLECTION, index)),
        );
    }
    Ok(absent)
}

pub(in crate::store) async fn create(database: &Database, requested: Document) -> Result<bool> {
    if !indexes().contains(&requested) {
        return Err("guild run index mismatch");
    }
    if !inspect(database)
        .await?
        .iter()
        .any(|(_, index)| index == &requested)
    {
        return Ok(false);
    }
    let response = database
        .run_command(doc! {"createIndexes":COLLECTION,"indexes":[requested],
        "maxTimeMS":10_000,"writeConcern":{"w":"majority","wtimeout":5000}})
        .await
        .map_err(|_| "guild run schema outcome uncertain")?;
    if response.contains_key("writeConcernError") {
        return Err("guild run schema acknowledgement uncertain");
    }
    Ok(true)
}
