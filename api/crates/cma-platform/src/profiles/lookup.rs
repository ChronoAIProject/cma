//! Exact profile and immutable revision lookups.

use mongodb::{
    bson::{doc, Document},
    Collection,
};
use serde::de::DeserializeOwned;

use crate::rules::profile_revision_lookup_key;

use super::store::ProfileStoreError;

// formal: no decision — Render the supplied identifier as a BSON equality filter.
pub fn profile_lookup_filter(id: &str) -> Document {
    doc! { "_id": id }
}

// formal: core — Render the verified identifier and 64-bit revision in the MongoDB filter. | rules::profile_revision_lookup_key
pub fn profile_revision_lookup_filter(profile_id: &str, revision: u32) -> Document {
    let (profile_id, revision) = profile_revision_lookup_key(profile_id, revision);
    doc! {
        "profile_id": profile_id,
        "revision": revision,
    }
}

// formal: no decision — Forward the MongoDB result and invoke the caller’s codec on a present BSON document.
pub fn decode_profile_lookup<T>(
    result: mongodb::error::Result<Option<Document>>,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    result
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(decode)
        .transpose()
}

// formal: no decision — Read the exact BSON filter and hand the returned row to the caller’s codec.
pub async fn get_profile<T: DeserializeOwned>(
    collection: &Collection<Document>,
    id: &str,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    let row = collection.find_one(profile_lookup_filter(id)).await;
    decode_profile_lookup(row, decode)
}

// formal: core — Read MongoDB using the verified revision filter, and hand the returned row to the caller’s codec. | rules::profile_revision_lookup_key
pub async fn get_revision<T: DeserializeOwned>(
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
