//! Owner profile retirement and idempotent readback.

use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};

use super::store::ProfileStoreError;

/// MongoDB filter and update for the first owner retirement.
pub struct OwnerRetirementWrite {
    pub filter: Document,
    pub update: Document,
}

pub fn prepare_owner_retirement(
    id: &str,
    owner: &SubjectId,
    retired_at: &str,
    schema_version: i64,
) -> OwnerRetirementWrite {
    OwnerRetirementWrite {
        filter: doc! {
            "_id": id,
            "owner": owner.as_str(),
            "record.internal": { "$ne": true },
            "document_schema_version": schema_version,
            "retired_at": Bson::Null,
        },
        update: doc! {
            "$set": {
                "updated_at": retired_at,
                "retired_at": retired_at,
                "record.updated_at": retired_at,
                "record.retired_at": retired_at,
            }
        },
    }
}

pub fn owner_retirement_readback(mut filter: Document) -> Document {
    filter.insert("retired_at", doc! { "$ne": Bson::Null });
    filter
}

pub async fn retire_profile(
    collection: &Collection<Document>,
    id: &str,
    owner: &SubjectId,
    retired_at: String,
    schema_version: i64,
) -> Result<(), ProfileStoreError> {
    let OwnerRetirementWrite { filter, update } =
        prepare_owner_retirement(id, owner, &retired_at, schema_version);
    let result = collection
        .update_one(filter.clone(), update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if result.matched_count == 1 {
        return Ok(());
    }
    collection
        .find_one(owner_retirement_readback(filter))
        .projection(doc! { "_id": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
        .map(|_| ())
        .ok_or(ProfileStoreError::NotFound)
}
