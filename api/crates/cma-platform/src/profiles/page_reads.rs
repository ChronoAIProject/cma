//! Ordinary profile and revision pages.

use cma_kit_mongo::unsigned;
use cma_types::SubjectId;
use futures_util::{Stream, TryStreamExt};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection,
};
use serde::de::DeserializeOwned;

use crate::rules::profile_page_limit_allowed;

use super::store::{ProfilePage, ProfilePageRequest, ProfileStoreError};
use super::ProfileError;

fn validate_page(page: &ProfilePageRequest) -> Result<(), ProfileStoreError> {
    if !profile_page_limit_allowed(page.limit) {
        Err(ProfileError::new("invalid_page", "limit").into())
    } else {
        Ok(())
    }
}

pub fn profile_listing_filter(
    owner: Option<&SubjectId>,
    public_only: bool,
    cursor: Option<&str>,
) -> Document {
    let mut filter = doc! { "record.internal": { "$ne": true } };
    if let Some(owner) = owner {
        filter.insert("owner", owner.as_str());
    }
    if public_only {
        filter.insert("visibility", "public");
        filter.insert("retired_at", Bson::Null);
    }
    if let Some(cursor) = cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    filter
}

pub fn revision_listing_filter(
    profile_found: bool,
    profile_id: &str,
    cursor: Option<&str>,
) -> Result<Document, ProfileStoreError> {
    if !profile_found {
        return Err(ProfileStoreError::NotFound);
    }
    let mut filter = doc! { "profile_id": profile_id };
    if let Some(cursor) = cursor {
        let revision = cursor
            .parse::<u32>()
            .map_err(|_| ProfileError::new("invalid_page", "cursor"))?;
        filter.insert("revision", doc! { "$lt": i64::from(revision) });
    }
    Ok(filter)
}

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
    let has_more = rows.len() > usize::from(limit);
    if has_more {
        rows.pop();
    }
    let next =
        has_more.then(|| encode_cursor(&rows.last().expect("a bounded page has a last row").0));
    Ok(ProfilePage {
        items: rows.into_iter().map(|(_, record)| record).collect(),
        next,
    })
}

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
        .limit(i64::from(page.limit) + 1)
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
        .limit(i64::from(page.limit) + 1)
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
