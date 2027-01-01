//! Add the owner credit-standing collection through the explicit migrator.

use super::Result;
use crate::store::schema::index_contract_v1::{inspect_collection, missing};
use cma_usage::credit_standing::CreditStandingStore;
use mongodb::{
    bson::{doc, serialize_to_document, Document},
    Database,
};
use sha2::{Digest, Sha256};

pub(super) use cma_usage::credit_standing::CREDIT_STANDING_COLLECTION as COLLECTION;
pub(super) const ID: &str = "am-account-credit-standing-v1";
pub(super) const INDEX_COUNT: i64 = 3;

pub(super) fn checksum() -> String {
    let mut hash = Sha256::new();
    hash.update(ID);
    hash.update(include_bytes!("credit_standing.rs"));
    hash.update(include_bytes!("../schema/index_contract_v1.rs"));
    if let Ok(indexes) = indexes() {
        for index in indexes {
            hash.update(index.to_string());
        }
    }
    format!("{:x}", hash.finalize())
}

fn indexes() -> Result<[Document; INDEX_COUNT as usize]> {
    Ok([
        doc! {"name": "credit_standing_erase_payer", "key": {"_id.payer": 1, "_id": 1}},
        serialize_to_document(&CreditStandingStore::pending_owner_index())
            .map_err(|_| "credit standing pending index is invalid")?,
        serialize_to_document(&CreditStandingStore::low_owner_index())
            .map_err(|_| "credit standing low owner index is invalid")?,
    ])
}

pub(in crate::store) async fn inspect(
    database: &Database,
) -> Result<Vec<(&'static str, Document)>> {
    let existing = inspect_collection(database, COLLECTION)
        .await
        .map_err(<&str>::from)?
        .unwrap_or_default();
    let mut absent = Vec::new();
    for index in indexes()? {
        absent.extend(
            missing(&existing, &index)?
                .into_iter()
                .map(|index| (COLLECTION, index)),
        );
    }
    Ok(absent)
}

pub(super) async fn create(database: &Database, requested: Document) -> Result<bool> {
    if !indexes()?.contains(&requested) {
        return Err("credit standing index does not match the migration");
    }
    if !inspect(database)
        .await?
        .iter()
        .any(|(_, index)| index == &requested)
    {
        return Ok(false);
    }
    let response = database
        .run_command(doc! {
            "createIndexes": COLLECTION,
            "indexes": [requested],
            "maxTimeMS": 10_000,
            "writeConcern": {"w": "majority", "wtimeout": 5000},
        })
        .await
        .map_err(|_| "credit standing schema outcome uncertain")?;
    if response.contains_key("writeConcernError") {
        return Err("credit standing schema acknowledgement uncertain");
    }
    Ok(true)
}
