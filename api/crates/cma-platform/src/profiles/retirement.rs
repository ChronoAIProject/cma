//! Owner profile retirement and idempotent readback.

use cma_types::SubjectId;
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};

use crate::rules::{confirm_retirement_readback, retirement_write_matched};

use super::store::ProfileStoreError;

/// MongoDB filter and update for the first owner retirement.
pub struct OwnerRetirementWrite {
    pub filter: Document,
    pub update: Document,
}

// formal: no decision — Put the owner, identifier, timestamp and schema version in the fixed BSON update.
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

// formal: no decision — Select a retired row within the same BSON owner and schema filter.
pub fn owner_retirement_readback(mut filter: Document) -> Document {
    filter.insert("retired_at", doc! { "$ne": Bson::Null });
    filter
}

// formal: core — Submit the BSON update through MongoDB and use the verified matched-row and readback outcomes. | rules::retirement_write_matched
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
    if retirement_write_matched(result.matched_count) {
        return Ok(());
    }
    let retired = collection
        .find_one(owner_retirement_readback(filter))
        .projection(doc! { "_id": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    confirm_retirement_readback(retired.is_some(), ProfileStoreError::NotFound)
}
