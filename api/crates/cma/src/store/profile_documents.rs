//! Shared BSON encoding and draft CAS updates for profile aggregates.

use layer2_core::profiles::store::ProfileStoreError;
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::sandbox_mongo::{
    read_record, record_bson, require_version, signed, DOCUMENT_SCHEMA_VERSION,
};

#[path = "profile_retained_reader.rs"]
mod retained_reader;

use cma_platform::profiles::document_encoding as encoding;

pub(in crate::store) use encoding::revision_key;
pub(super) use encoding::ProfileDocumentInput;

pub(super) fn profile_document<T: Serialize>(
    input: &ProfileDocumentInput<'_, T>,
) -> Result<Document, ProfileStoreError> {
    encoding::profile_document(input, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn revision_document<T: Serialize>(
    profile_id: &str,
    revision: u32,
    record: &T,
) -> Result<Document, ProfileStoreError> {
    encoding::revision_document(profile_id, revision, record, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn decode_record<T: DeserializeOwned>(
    document: &Document,
) -> Result<T, ProfileStoreError> {
    let hydrated = retained_reader::hydrate(document)?;
    read_record(hydrated.as_ref().unwrap_or(document)).map_err(ProfileStoreError::Corrupt)
}

pub(super) fn is_retained_profile(document: &Document) -> Result<bool, ProfileStoreError> {
    retained_reader::is_retained(document)
}

fn aggregate_document<T: Serialize>(record: &T) -> Result<Document, ProfileStoreError> {
    match record_bson(record).map_err(ProfileStoreError::Corrupt)? {
        Bson::Document(document) => Ok(document),
        _ => Err(ProfileStoreError::Corrupt(
            "profile aggregate did not encode as a document".into(),
        )),
    }
}

fn required_field(record: &Document, name: &str) -> Result<Bson, ProfileStoreError> {
    record
        .get(name)
        .cloned()
        .ok_or_else(|| ProfileStoreError::Corrupt(format!("profile aggregate has no {name}")))
}

fn optional_field(record: &Document, name: &str) -> Bson {
    record.get(name).cloned().unwrap_or(Bson::Null)
}

pub(super) async fn save_draft<T: Serialize>(
    collection: &Collection<Document>,
    expected: u64,
    input: ProfileDocumentInput<'_, T>,
) -> Result<(), ProfileStoreError> {
    let (filter, update) = draft_mutation(expected, &input)?;
    let result = collection
        .update_one(filter, update)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    if result.matched_count == 1 {
        return Ok(());
    }
    Err(classify_profile_miss(collection, input.id).await?)
}

pub(super) fn draft_mutation<T: Serialize>(
    expected: u64,
    input: &ProfileDocumentInput<'_, T>,
) -> Result<(Document, Document), ProfileStoreError> {
    let next = expected.checked_add(1).ok_or(ProfileStoreError::Conflict)?;
    if input.draft_version != next || input.retired_at.is_some() {
        return Err(ProfileStoreError::Conflict);
    }

    let record = aggregate_document(input.record)?;
    let expected =
        signed(expected, "expected draft version").map_err(|_| ProfileStoreError::Conflict)?;
    let uses_count =
        signed(input.uses_count, "profile use count").map_err(|_| ProfileStoreError::Conflict)?;
    let visibility = record_bson(&input.visibility).map_err(ProfileStoreError::Corrupt)?;
    let mut filter = doc! {
        "_id": input.id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": input.owner.as_str(),
        "visibility": visibility,
        "kind": input.kind,
        "uses_count": uses_count,
        "draft_version": expected,
        "record.draft_version": expected,
        "retired_at": Bson::Null,
        "account_erasure_fenced": { "$ne": true },
    };
    for name in ["id", "owner", "visibility", "uses_count", "created_at"] {
        filter.insert(format!("record.{name}"), required_field(&record, name)?);
    }
    // Missing marks legacy user profiles; a draft cannot change its origin.
    filter.insert("record.internal", optional_field(&record, "internal"));
    filter.insert("record.forked_from", optional_field(&record, "forked_from"));
    filter.insert("record.retired_at", Bson::Null);

    if input.kind == "sandbox"
        && record
            .get_document("availability")
            .is_ok_and(|policy| matches!(policy.get_bool("warmup_enabled"), Ok(true)))
    {
        filter.insert("last_revision", doc! { "$gt": 0_i64 });
    }
    let mut update = doc! {
        "$set": {
            "name": input.name,
            "description": input.description,
            "draft_version": signed(input.draft_version, "profile draft version")
                .map_err(|_| ProfileStoreError::Conflict)?,
            "updated_at": input.updated_at,
            "record.name": required_field(&record, "name")?,
            "record.description": required_field(&record, "description")?,
            "record.draft": required_field(&record, "draft")?,
            "record.draft_version": required_field(&record, "draft_version")?,
            "record.updated_at": required_field(&record, "updated_at")?,
        }
    };
    if input.kind == "sandbox" {
        update
            .get_document_mut("$set")
            .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))?
            .insert(
                "record.availability",
                required_field(&record, "availability")?,
            );
    }
    Ok((filter, update))
}

async fn classify_profile_miss(
    collection: &Collection<Document>,
    id: &str,
) -> Result<ProfileStoreError, ProfileStoreError> {
    match collection
        .find_one(doc! { "_id": id })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
    {
        None => Ok(ProfileStoreError::NotFound),
        Some(document) => {
            require_version(&document).map_err(ProfileStoreError::Corrupt)?;
            Ok(ProfileStoreError::Conflict)
        }
    }
}

#[cfg(test)]
#[path = "profile_retained_reader_tests.rs"]
mod retained_reader_tests;
