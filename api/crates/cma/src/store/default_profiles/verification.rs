use layer2_core::{profiles::ProfileStoreError, StoreError, DEFAULT_PROFILE_REVISION};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;
use serde::de::DeserializeOwned;

use super::super::sandbox_mongo::{read_record, require_version};
use super::{profile_store_error, SEEDED_AT};

pub(super) async fn verify_profile<T: PartialEq + DeserializeOwned>(
    collection: &Collection<Document>,
    id: &str,
    expected: &T,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    usage: fn(&mut T) -> &mut u64,
    contain_documents: bool,
) -> Result<bool, StoreError> {
    let document = required_document(collection, id).await?;
    let publication_matches = document
        .get_i64("last_revision")
        .is_ok_and(|revision| revision == i64::from(DEFAULT_PROFILE_REVISION))
        && document.get("latest_published_at") == Some(&Bson::String(SEEDED_AT.into()));
    if !publication_matches {
        if contain_documents {
            return hold_default_metadata(collection, &document, |record| {
                default_profile_matches(record, expected, usage)
            });
        }
        return Err(StoreError::Malformed(format!(
            "deployment default {id} disagrees with this process configuration"
        )));
    }
    let Some(actual) = decode_default(collection, id, &document, decode)? else {
        return Ok(false);
    };
    if default_profile_matches(actual, expected, usage) {
        return Ok(true);
    }
    Err(StoreError::Malformed(format!(
        "deployment default {id} disagrees with this process configuration"
    )))
}

pub(super) fn default_profile_matches<T: PartialEq>(
    mut actual: T,
    expected: &T,
    usage: fn(&mut T) -> &mut u64,
) -> bool {
    // Usage is derived activity, not deployment configuration. Never write it back.
    *usage(&mut actual) = 0;
    &actual == expected
}

pub(super) async fn verify_revision<T: PartialEq + DeserializeOwned>(
    collection: &Collection<Document>,
    profile_id: &str,
    expected: &T,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    contain_documents: bool,
) -> Result<bool, StoreError> {
    let id = format!("{profile_id}:{DEFAULT_PROFILE_REVISION:010}");
    let document = required_document(collection, &id).await?;
    if document.get_str("profile_id").ok() != Some(profile_id)
        || !super::super::sandbox_mongo::i64_field_matches(
            &document,
            "revision",
            i64::from(DEFAULT_PROFILE_REVISION),
        )
    {
        if contain_documents {
            return hold_default_metadata(collection, &document, |record: T| &record == expected);
        }
        return Err(StoreError::Malformed(format!(
            "deployment default revision {id} disagrees with this process configuration"
        )));
    }
    let Some(actual) = decode_default(collection, &id, &document, decode)? else {
        return Ok(false);
    };
    if &actual == expected {
        return Ok(true);
    }
    Err(StoreError::Malformed(format!(
        "deployment default revision {id} disagrees with this process configuration"
    )))
}

fn hold_default_metadata<T: DeserializeOwned>(
    collection: &Collection<Document>,
    document: &Document,
    matches: impl FnOnce(T) -> bool,
) -> Result<bool, StoreError> {
    require_version(document).map_err(StoreError::Malformed)?;
    if document.contains_key("account_erasure_retained")
        || read_record::<T>(document).is_ok_and(|record| !matches(record))
    {
        return Err(StoreError::Malformed(
            "deployment default payload conflicts with process configuration".into(),
        ));
    }
    super::super::schema::log_held_document(collection.name(), document.get("_id"));
    Ok(false)
}

fn decode_default<T: DeserializeOwned>(
    collection: &Collection<Document>,
    id: &str,
    document: &Document,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, StoreError> {
    require_version(document).map_err(StoreError::Malformed)?;
    match decode(document) {
        Ok(record) => Ok(Some(record)),
        Err(ProfileStoreError::Corrupt(_))
            if !document.contains_key("account_erasure_retained")
                && read_record::<T>(document).is_err() =>
        {
            tracing::error!(
                collection = collection.name(),
                document_id = id,
                failure = "malformed_profile_payload",
                "Deployment default Profile quarantined in place"
            );
            Ok(None)
        }
        Err(error) => Err(profile_store_error(error)),
    }
}

async fn required_document(
    collection: &Collection<Document>,
    id: &str,
) -> Result<Document, StoreError> {
    collection
        .find_one(doc! { "_id": id })
        .await
        .map_err(|error| StoreError::Unavailable(error.to_string()))?
        .ok_or_else(|| StoreError::Malformed(format!("default profile document {id} is missing")))
}
