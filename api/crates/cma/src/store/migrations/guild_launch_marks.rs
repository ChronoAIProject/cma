//! Explicit additive schema for what is recorded against the uses of
//! Guild launch grants.
use super::Result;
use crate::store::schema::index_contract_v1::{inspect_collection, missing};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(in crate::store) use crate::store::guild_launch::MARKS as COLLECTION;
pub(super) const ID: &str = "am-guild-launch-marks-v1";
pub(super) const INDEX_COUNT: i64 = 2;

pub(super) fn checksum() -> String {
    let mut hash = Sha256::new();
    hash.update(ID);
    hash.update(include_bytes!("guild_launch_marks.rs"));
    hash.update(include_bytes!("../schema/index_contract_v1.rs"));
    format!("{:x}", hash.finalize())
}

fn indexes() -> [Document; INDEX_COUNT as usize] {
    [
        // Created first: account erasure pages by this key, so the
        // collection never exists without it.
        doc! {"name":"guild_launch_mark_owner","key":{"owner":1,"_id":1}},
        // Each mark carries its own deadline and is removed when it passes.
        doc! {"name":"guild_launch_mark_expiry","key":{"expire_at":1},"expireAfterSeconds":0},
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
        return Err("guild launch mark index drift");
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
        return Err("guild launch mark index mismatch");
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
        .map_err(|_| "guild launch mark schema outcome uncertain")?;
    if response.contains_key("writeConcernError") {
        return Err("guild launch mark schema acknowledgement uncertain");
    }
    Ok(true)
}
