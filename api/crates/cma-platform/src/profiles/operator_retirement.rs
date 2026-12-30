//! Operator profile retirement and idempotent readback.

use super::{store::ProfileStoreError, ProfileAdminSummary, ProfileKind, ProfileLocator};
use crate::rules::{
    operator_retirable_profile, operator_retirement_evidence, operator_retirement_write,
    OperatorRetirementWrite,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    Collection,
};

// formal: core — Select the deployment default identifier for this profile kind and apply the verified protection rule. | rules::operator_retirable_profile
pub fn require_retirable_profile(locator: &ProfileLocator) -> Result<(), ProfileStoreError> {
    let default_id = match locator.kind() {
        ProfileKind::Agent => crate::DEFAULT_AGENT_PROFILE_ID,
        ProfileKind::Workspace => crate::DEFAULT_WORKSPACE_PROFILE_ID,
        ProfileKind::Sandbox => crate::DEFAULT_SANDBOX_PROFILE_ID,
    };
    operator_retirable_profile(locator.as_str(), default_id, ProfileStoreError::Protected)
}

pub enum RetirementDocument {
    Updated(Document),
    Existing(Document),
}

// formal: no decision — Render the supplied time into the fixed retirement update fields.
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

// formal: no decision — Render the supplied identity, kind and schema version in the fixed MongoDB filter.
pub fn retirement_filter(id: &str, kind: &str, schema_version: i64) -> Document {
    doc! {
        "_id": id,
        "document_schema_version": schema_version,
        "kind": kind,
        "record.internal": { "$ne": true },
        "retired_at": Bson::Null,
    }
}

// formal: core — Apply the MongoDB update and use the verified disposition to require readback on a miss. | rules::operator_retirement_write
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
    if let OperatorRetirementWrite::Updated(document) = operator_retirement_write(updated) {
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

// formal: core — Decode the BSON row before applying the verified readback evidence check. | rules::operator_retirement_evidence
pub fn verify_retired(
    document: RetirementDocument,
    decode: fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
) -> Result<ProfileAdminSummary, ProfileStoreError> {
    let (document, must_already_be_retired) = match document {
        RetirementDocument::Updated(document) => (document, false),
        RetirementDocument::Existing(document) => (document, true),
    };
    let summary = decode(&document)?;
    operator_retirement_evidence(
        must_already_be_retired,
        summary.retired_at.is_some(),
        ProfileStoreError::Conflict,
    )?;
    Ok(summary)
}
