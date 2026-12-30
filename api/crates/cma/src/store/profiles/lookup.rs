//! Exact profile and immutable revision lookups.

use super::*;

pub(in crate::store) fn profile_lookup_filter(id: &str) -> Document {
    doc! { "_id": id }
}

pub(in crate::store) fn profile_revision_lookup_filter(
    profile_id: &str,
    revision: u32,
) -> Document {
    doc! {
        "profile_id": profile_id,
        "revision": i64::from(revision),
    }
}

pub(in crate::store) fn decode_profile_lookup<T>(
    result: mongodb::error::Result<Option<Document>>,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    result
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(decode)
        .transpose()
}

pub(in crate::store) async fn get_profile<T: DeserializeOwned>(
    collection: &Collection<Document>,
    id: &str,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    let row = collection.find_one(profile_lookup_filter(id)).await;
    decode_profile_lookup(row, decode)
}

pub(in crate::store) async fn get_revision<T: DeserializeOwned>(
    collection: &Collection<Document>,
    profile_id: &str,
    revision: u32,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    let row = collection
        .find_one(profile_revision_lookup_filter(profile_id, revision))
        .await;
    decode_profile_lookup(row, decode)
}

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod lookup_tests;
