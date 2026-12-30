//! BSON encoders for profile aggregates and immutable revisions.

use layer2_core::{
    ids::SubjectId,
    profiles::{store::ProfileStoreError, ProfileVisibility},
};
use mongodb::bson::{doc, Bson, Document};
use serde::Serialize;

use super::{nullable, record_bson, signed};

pub(in crate::store) struct ProfileDocumentInput<'a, T> {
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

pub(in crate::store) fn profile_document<T: Serialize>(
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
        "retired_at": nullable(input.retired_at),
        "record": record_bson(input.record).map_err(ProfileStoreError::Corrupt)?,
    })
}

pub(in crate::store) fn revision_key(profile_id: &str, revision: u32) -> String {
    format!("{profile_id}:{revision:010}")
}

pub(in crate::store) fn revision_document<T: Serialize>(
    profile_id: &str,
    revision: u32,
    record: &T,
    schema_version: i64,
) -> Result<Document, ProfileStoreError> {
    Ok(doc! {
        "_id": revision_key(profile_id, revision),
        "document_schema_version": schema_version,
        "profile_id": profile_id,
        "revision": i64::from(revision),
        "record": record_bson(record).map_err(ProfileStoreError::Corrupt)?,
    })
}

#[cfg(test)]
#[path = "encoding_tests.rs"]
mod encoding_tests;
