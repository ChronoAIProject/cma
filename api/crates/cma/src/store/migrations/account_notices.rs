//! Explicit additive schema for the notices that a person can no longer
//! sign in.
use super::Result;
use crate::store::schema::index_contract_v1::{inspect_collection, missing};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(in crate::store) use crate::store::account_notices::COLLECTION;
pub(super) const ID: &str = "am-account-disable-notices-v1";
pub(super) const INDEX_COUNT: i64 = 3;

pub(super) fn checksum() -> String {
    let mut hash = Sha256::new();
    hash.update(ID);
    hash.update(include_bytes!("account_notices.rs"));
    hash.update(include_bytes!("../schema/index_contract_v1.rs"));
    format!("{:x}", hash.finalize())
}

fn indexes() -> [Document; INDEX_COUNT as usize] {
    [
        // Created first: account erasure pages by this key, so the
        // collection never exists without it. A finished notice no longer
        // has the field.
        doc! {"name":"account_disable_notice_subject","key":{"subject":1,"_id":1}},
        // The notices still to be acted on, earliest first.
        doc! {"name":"account_disable_notice_due","key":{"state":1,"due_at":1,"_id":1}},
        // Each notice carries its own deadline and is removed when it passes.
        doc! {"name":"account_disable_notice_expiry","key":{"expire_at":1},"expireAfterSeconds":0},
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
        return Err("account notice index drift");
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
        return Err("account notice index mismatch");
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
        .map_err(|_| "account notice schema outcome uncertain")?;
    if response.contains_key("writeConcernError") {
        return Err("account notice schema acknowledgement uncertain");
    }
    Ok(true)
}
