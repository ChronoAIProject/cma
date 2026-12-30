//! BSON encoders for profile aggregates and immutable revisions.

use cma_kit_mongo::{record_bson, signed};
use cma_types::SubjectId;
use mongodb::bson::{doc, Bson, Document};
use serde::Serialize;

use crate::rules::profile_revision_lookup_key;

use super::{store::ProfileStoreError, ProfileVisibility};

pub struct ProfileDocumentInput<'a, T> {
    pub id: &'a str,
    pub owner: &'a SubjectId,
    pub name: &'a str,
    pub description: &'a str,
    pub visibility: ProfileVisibility,
    pub kind: &'a str,
    pub uses_count: u64,
    pub draft_version: u64,
    pub updated_at: &'a str,
    pub retired_at: Option<&'a String>,
    pub record: &'a T,
}

// formal: no decision — Render the profile fields, using Kit Mongo's checked numeric conversions and BSON encoder.
pub fn profile_document<T: Serialize>(
    input: &ProfileDocumentInput<'_, T>,
    schema_version: i64,
) -> Result<Document, ProfileStoreError> {
    Ok(doc! {
        "_id": input.id,
        "document_schema_version": schema_version,
        "owner": input.owner.as_str(),
        "name": input.name,
        "description": input.description,
        "visibility": record_bson(&input.visibility).map_err(ProfileStoreError::Corrupt)?,
        "kind": input.kind,
        "uses_count": signed(input.uses_count, "profile use count")
            .map_err(ProfileStoreError::Corrupt)?,
        "draft_version": signed(input.draft_version, "profile draft version")
            .map_err(ProfileStoreError::Corrupt)?,
        "last_revision": 0_i64,
        "latest_published_at": Bson::Null,
        "updated_at": input.updated_at,
        "retired_at": input.retired_at.cloned().map(Bson::String).unwrap_or(Bson::Null),
        "record": record_bson(input.record).map_err(ProfileStoreError::Corrupt)?,
    })
}

// formal: no decision — Format the exact supplied identifier and zero-padded revision key.
pub fn revision_key(profile_id: &str, revision: u32) -> String {
    format!("{profile_id}:{revision:010}")
}

// formal: core — Encode the BSON revision with the verified identity and exact numeric value. | rules::profile_revision_lookup_key
pub fn revision_document<T: Serialize>(
    profile_id: &str,
    revision: u32,
    record: &T,
    schema_version: i64,
) -> Result<Document, ProfileStoreError> {
    let (id, stored_revision) = profile_revision_lookup_key(profile_id, revision);
    Ok(doc! {
        "_id": revision_key(id, revision),
        "document_schema_version": schema_version,
        "profile_id": id,
        "revision": stored_revision,
        "record": record_bson(record).map_err(ProfileStoreError::Corrupt)?,
    })
}
