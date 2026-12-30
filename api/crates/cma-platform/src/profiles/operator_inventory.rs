//! Cross-kind operator inventory of profiles.

use super::{
    store::{ProfilePage, ProfileStoreError},
    ProfileAdminQuery, ProfileAdminSummary, ProfileError, ProfileKind, ProfileVisibility,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::cmp::Ordering;

use crate::rules::{
    operator_inventory_includes_kind, operator_inventory_window, operator_profile_visibility,
    profile_page_limit_allowed, profile_summary_scan_bounds, summary_id_before,
};

pub struct InventorySource<'a> {
    pub collection: &'a Collection<Document>,
    pub decode: fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
}

// formal: core — Use the verified visibility tag in the fixed BSON inventory predicate. | rules::operator_profile_visibility
pub fn admin_filter(query: &ProfileAdminQuery) -> Document {
    let mut filter = doc! { "record.internal": { "$ne": true } };
    if let Some(owner) = &query.owner {
        filter.insert("owner", owner.as_str());
    }
    let public = query
        .visibility
        .map(|visibility| matches!(visibility, ProfileVisibility::Public));
    if let Some(visibility) = operator_profile_visibility(public) {
        filter.insert("visibility", visibility);
    }
    if let Some(cursor) = &query.page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    filter
}

// formal: core — Read the BSON cursor with the verified lookahead bound. | rules::profile_summary_scan_bounds
async fn documents(
    collection: &Collection<Document>,
    query: &ProfileAdminQuery,
) -> Result<Vec<Document>, ProfileStoreError> {
    let mut cursor = collection
        .find(admin_filter(query))
        .sort(doc! { "_id": 1 })
        .limit(profile_summary_scan_bounds(query.page.limit).0)
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    let mut rows = Vec::new();
    while let Some(document) = cursor
        .try_next()
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?
    {
        rows.push(document);
    }
    Ok(rows)
}

// formal: core — Read the selected collection with the verified bound and apply the caller's decoder. | rules::profile_summary_scan_bounds
async fn append_kind(
    rows: &mut Vec<ProfileAdminSummary>,
    collection: &Collection<Document>,
    query: &ProfileAdminQuery,
    decode: fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
) -> Result<(), ProfileStoreError> {
    for document in documents(collection, query).await? {
        rows.push(decode(&document)?);
    }
    Ok(())
}

// formal: core — Enforce the verified limit and read the selected kind sources in their fixed order. | rules::operator_inventory_includes_kind
pub async fn list_profiles(
    query: &ProfileAdminQuery,
    sources: [InventorySource<'_>; 3],
) -> Result<ProfilePage<ProfileAdminSummary>, ProfileStoreError> {
    if !profile_page_limit_allowed(query.page.limit) {
        return Err(ProfileError::new("invalid_page", "limit").into());
    }
    let mut rows = Vec::new();
    for source in selected_sources(query.kind, sources) {
        append_kind(&mut rows, source.collection, query, source.decode).await?;
    }
    Ok(assemble_page(rows, query.page.limit))
}

// formal: core — Select the fixed kind sources using the verified filter decision. | rules::operator_inventory_includes_kind
pub fn selected_sources<T>(
    filter: Option<ProfileKind>,
    sources: [T; 3],
) -> impl Iterator<Item = T> {
    let filter = filter.map(ProfileKind::as_str);
    [
        ProfileKind::Agent,
        ProfileKind::Workspace,
        ProfileKind::Sandbox,
    ]
    .into_iter()
    .zip(sources)
    .filter_map(move |(kind, source)| {
        operator_inventory_includes_kind(filter, kind.as_str()).then_some(source)
    })
}

// formal: blocked — Rust slice::sort_by provides the stable sort. The UTF-8 comparison and page window are verified by rules::summary_id_before and rules::operator_inventory_window.
pub fn assemble_page(
    mut rows: Vec<ProfileAdminSummary>,
    limit: u16,
) -> ProfilePage<ProfileAdminSummary> {
    rows.sort_by(|left, right| {
        let left = left.id.as_bytes();
        let right = right.id.as_bytes();
        if summary_id_before(left, right) {
            Ordering::Less
        } else if summary_id_before(right, left) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    let (retained, index) = operator_inventory_window(rows.len(), limit);
    rows.truncate(retained);
    let next = index.map(|index| rows[index].id.clone());
    ProfilePage { items: rows, next }
}
