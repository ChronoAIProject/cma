//! Explicit additive schema for Guild launch grants, their uses and the
//! archive notices owed to Guild.
use super::Result;
use crate::store::schema::index_contract_v1::{inspect_collection, missing};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(in crate::store) use crate::store::guild_launch::{ARCHIVE_TODOS, COLLECTIONS, GRANTS, USES};
pub(super) const ID: &str = "am-guild-launch-v1";
pub(super) const INDEX_COUNT: i64 = 11;

pub(super) fn checksum() -> String {
    let mut hash = Sha256::new();
    hash.update(ID);
    hash.update(include_bytes!("guild_launch.rs"));
    hash.update(include_bytes!("../schema/index_contract_v1.rs"));
    format!("{:x}", hash.finalize())
}

fn indexes(collection: &str) -> Result<Vec<Document>> {
    match collection {
        GRANTS => Ok(vec![
            // Created first: account erasure pages by this key, so the
            // collection never exists without it.
            doc! {"name":"guild_launch_grant_owner","key":{"owner":1,"_id":1}},
            // A share holds one active grant at a time.
            doc! {"name":"guild_launch_grant_share_active","unique":true,
            "key":{"share_id":1},"partialFilterExpression":{"state":"active"}},
            // A request key creates one grant of a share.
            doc! {"name":"guild_launch_grant_share_key","unique":true,
            "key":{"share_id":1,"key_sha256":1}},
            doc! {"name":"guild_launch_grant_share_granted",
            "key":{"share_id":1,"granted_at":-1,"_id":-1}},
            doc! {"name":"guild_launch_grant_state_expiry","key":{"state":1,"expires_at":1}},
            doc! {"name":"guild_launch_grant_stopping","key":{"end.phase":1,"_id":1},
            "partialFilterExpression":{"end.phase":"stopping"}},
        ]),
        USES => Ok(vec![
            doc! {"name":"guild_launch_use_owner","key":{"owner":1,"_id":1}},
            // A run key is used once per share.
            doc! {"name":"guild_launch_use_share_key","unique":true,
            "key":{"share_id":1,"use_key":1}},
            // A share has one unsettled use at a time.
            doc! {"name":"guild_launch_use_share_open","unique":true,
            "key":{"share_id":1},"partialFilterExpression":{"open":true}},
            doc! {"name":"guild_launch_use_grant","key":{"grant_id":1,"_id":1}},
        ]),
        // Each notice carries its own deadline and is removed when it passes.
        ARCHIVE_TODOS => Ok(vec![doc! {"name":"guild_archive_todo_expiry",
        "key":{"expire_at":1},"expireAfterSeconds":0}]),
        _ => Err("guild launch collection mismatch"),
    }
}

pub(in crate::store) async fn inspect(
    database: &Database,
) -> Result<Vec<(&'static str, Document)>> {
    let mut absent = Vec::new();
    for collection in COLLECTIONS {
        let desired = indexes(collection)?;
        let existing = inspect_collection(database, collection)
            .await
            .map_err(<&str>::from)?
            .unwrap_or_default();
        if existing.iter().any(|actual| {
            actual.get_str("name").ok() != Some("_id_")
                && !desired
                    .iter()
                    .any(|wanted| wanted.get("name") == actual.get("name"))
        }) {
            return Err("guild launch index drift");
        }
        for index in &desired {
            absent.extend(
                missing(&existing, index)?
                    .into_iter()
                    .map(|index| (collection, index)),
            );
        }
    }
    Ok(absent)
}

pub(in crate::store) async fn create(
    database: &Database,
    collection: &str,
    requested: Document,
) -> Result<bool> {
    if !indexes(collection)?.contains(&requested) {
        return Err("guild launch index mismatch");
    }
    if !inspect(database)
        .await?
        .iter()
        .any(|(name, index)| *name == collection && index == &requested)
    {
        return Ok(false);
    }
    let response = database
        .run_command(doc! {"createIndexes":collection,"indexes":[requested],
        "maxTimeMS":10_000,"writeConcern":{"w":"majority","wtimeout":5000}})
        .await
        .map_err(|_| "guild launch schema outcome uncertain")?;
    if response.contains_key("writeConcernError") {
        return Err("guild launch schema acknowledgement uncertain");
    }
    Ok(true)
}
