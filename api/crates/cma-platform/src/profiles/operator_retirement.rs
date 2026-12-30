//! Operator profile retirement and idempotent readback.

use super::{store::ProfileStoreError, ProfileAdminSummary, ProfileLocator};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    Collection,
};

pub fn require_retirable_profile(locator: &ProfileLocator) -> Result<(), ProfileStoreError> {
    let protected = match locator {
        ProfileLocator::Agent(id) => id.as_str() == crate::DEFAULT_AGENT_PROFILE_ID,
        ProfileLocator::Workspace(id) => id.as_str() == crate::DEFAULT_WORKSPACE_PROFILE_ID,
        ProfileLocator::Sandbox(id) => id.as_str() == crate::DEFAULT_SANDBOX_PROFILE_ID,
    };
    if protected {
        return Err(ProfileStoreError::Protected);
    }
    Ok(())
}

pub enum RetirementDocument {
    Updated(Document),
    Existing(Document),
}

pub fn retirement_update(retired_at: &str) -> Document {
    doc! {
        "$set": {
            "updated_at": retired_at,
            "retired_at": retired_at,
            "record.updated_at": retired_at,
            "record.retired_at": retired_at,
        }
    }
}

pub fn retirement_filter(id: &str, kind: &str, schema_version: i64) -> Document {
    doc! {
        "_id": id,
        "document_schema_version": schema_version,
        "kind": kind,
        "record.internal": { "$ne": true },
        "retired_at": Bson::Null,
    }
}

pub async fn retire_document(
    collection: &Collection<Document>,
    id: &str,
    kind: &str,
    retired_at: &str,
    schema_version: i64,
    require_version: fn(&Document) -> Result<(), String>,
) -> Result<RetirementDocument, ProfileStoreError> {
    let updated = collection
        .find_one_and_update(
            retirement_filter(id, kind, schema_version),
            retirement_update(retired_at),
        )
        .return_document(ReturnDocument::After)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if let Some(document) = updated {
        return Ok(RetirementDocument::Updated(document));
    }
    let existing = collection
        .find_one(doc! { "_id": id, "record.internal": { "$ne": true } })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
        .ok_or(ProfileStoreError::NotFound)?;
    require_version(&existing).map_err(ProfileStoreError::Corrupt)?;
    Ok(RetirementDocument::Existing(existing))
}

pub fn verify_retired(
    document: RetirementDocument,
    decode: fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
) -> Result<ProfileAdminSummary, ProfileStoreError> {
    let (document, must_already_be_retired) = match document {
        RetirementDocument::Updated(document) => (document, false),
        RetirementDocument::Existing(document) => (document, true),
    };
    let summary = decode(&document)?;
    if must_already_be_retired && summary.retired_at.is_none() {
        return Err(ProfileStoreError::Conflict);
    }
    Ok(summary)
}
