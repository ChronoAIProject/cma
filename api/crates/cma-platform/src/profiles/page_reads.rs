//! Ordinary profile and revision pages.

use cma_kit_mongo::unsigned;
use cma_types::SubjectId;
use futures_util::{Stream, TryStreamExt};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};
use serde::de::DeserializeOwned;

use crate::rules::{
    profile_listing_plan, profile_page_limit_allowed, profile_summary_scan_bounds,
    require_profile_for_revision_page, trim_profile_page,
};

use super::store::{ProfilePage, ProfilePageRequest, ProfileStoreError};
use super::ProfileError;

// formal: core — Apply the verified page bound before issuing a MongoDB read. | rules::profile_page_limit_allowed
fn validate_page(page: &ProfilePageRequest) -> Result<(), ProfileStoreError> {
    if !profile_page_limit_allowed(page.limit) {
        Err(ProfileError::new("invalid_page", "limit").into())
    } else {
        Ok(())
    }
}

// formal: core — Render the verified ownership, visibility and cursor plan as a BSON query. | rules::profile_listing_plan
pub fn profile_listing_filter(
    owner: Option<&SubjectId>,
    public_only: bool,
    cursor: Option<&str>,
) -> Document {
    let plan = profile_listing_plan(owner.map(SubjectId::as_str), public_only, cursor);
    let mut filter = doc! { "record.internal": { "$ne": true } };
    if let Some(owner) = plan.owner {
        filter.insert("owner", owner);
    }
    if let Some(visibility) = plan.public_visibility {
        filter.insert("visibility", visibility);
        filter.insert("retired_at", Bson::Null);
    }
    if let Some(cursor) = plan.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    filter
}

// formal: core — Check verified profile presence before parsing the revision cursor and rendering BSON. | rules::require_profile_for_revision_page
pub fn revision_listing_filter(
    profile_found: bool,
    profile_id: &str,
    cursor: Option<&str>,
) -> Result<Document, ProfileStoreError> {
    require_profile_for_revision_page(profile_found, ProfileStoreError::NotFound)?;
    let mut filter = doc! { "profile_id": profile_id };
    if let Some(cursor) = cursor {
        let revision = cursor
            .parse::<u32>()
            .map_err(|_| ProfileError::new("invalid_page", "cursor"))?;
        filter.insert("revision", doc! { "$lt": i64::from(revision) });
    }
    Ok(filter)
}

// formal: core — Decode the cursor, trim the lookahead with the verified rule and format the last retained key. | rules::trim_profile_page
pub async fn read_page_rows<T, K>(
    mut stream: impl Stream<Item = mongodb::error::Result<Document>> + Unpin,
    limit: u16,
    key: fn(&Document) -> Result<K, ProfileStoreError>,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    encode_cursor: fn(&K) -> String,
) -> Result<ProfilePage<T>, ProfileStoreError> {
    let mut rows = Vec::new();
    while let Some(document) = stream
        .try_next()
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
    {
        rows.push((key(&document)?, decode(&document)?));
    }
    let (rows, cursor) = trim_profile_page(rows, limit);
    let next = cursor.map(|index| encode_cursor(&rows[index].0));
    Ok(ProfilePage {
        items: rows.into_iter().map(|(_, record)| record).collect(),
        next,
    })
}

// formal: core — Read profiles with the verified one-row lookahead and the caller's codecs. | rules::profile_summary_scan_bounds
pub async fn list_profiles<T: DeserializeOwned>(
    collection: &Collection<Document>,
    owner: Option<&SubjectId>,
    public_only: bool,
    page: &ProfilePageRequest,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<ProfilePage<T>, ProfileStoreError> {
    validate_page(page)?;
    let cursor = collection
        .find(profile_listing_filter(
            owner,
            public_only,
            page.cursor.as_deref(),
        ))
        .sort(doc! { "_id": 1 })
        .limit(profile_summary_scan_bounds(page.limit).0)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    read_page_rows(
        cursor,
        page.limit,
        |document| {
            document
                .get_str("_id")
                .map(str::to_owned)
                .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))
        },
        decode,
        String::clone,
    )
    .await
}

// formal: core — Read revision history with the verified one-row lookahead and the caller's codec. | rules::profile_summary_scan_bounds
pub async fn list_revisions<T: DeserializeOwned>(
    profiles: &Collection<Document>,
    revisions: &Collection<Document>,
    profile_id: &str,
    page: &ProfilePageRequest,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<ProfilePage<T>, ProfileStoreError> {
    validate_page(page)?;
    let profile = profiles
        .find_one(doc! { "_id": profile_id })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    let filter = revision_listing_filter(profile.is_some(), profile_id, page.cursor.as_deref())?;
    let cursor = revisions
        .find(filter)
        .sort(doc! { "revision": -1 })
        .limit(profile_summary_scan_bounds(page.limit).0)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    read_page_rows(
        cursor,
        page.limit,
        |document| {
            document
                .get_i64("revision")
                .map_err(|error| ProfileStoreError::Corrupt(error.to_string()))
                .and_then(|value| {
                    unsigned(value, "profile revision").map_err(ProfileStoreError::Corrupt)
                })
        },
        decode,
        u64::to_string,
    )
    .await
}
