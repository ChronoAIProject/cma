//! Cross-kind operator inventory of profiles.

use futures_util::TryStreamExt;
use layer2_core::profiles::{
    store::{ProfilePage, ProfileStoreError},
    ProfileAdminQuery, ProfileAdminSummary, ProfileKind,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::super::profiles::MAX_PROFILE_PAGE;

pub(in crate::store) struct InventorySource<'a> {
    pub collection: &'a Collection<Document>,
    pub decode: fn(&Document) -> Result<ProfileAdminSummary, ProfileStoreError>,
}

pub(in crate::store) fn admin_filter(query: &ProfileAdminQuery) -> Document {
    let mut filter = doc! { "record.internal": { "$ne": true } };
    if let Some(owner) = &query.owner {
        filter.insert("owner", owner.as_str());
    }
    if let Some(visibility) = query.visibility {
        filter.insert(
            "visibility",
            match visibility {
                layer2_core::profiles::ProfileVisibility::Private => "private",
                layer2_core::profiles::ProfileVisibility::Public => "public",
            },
        );
    }
    if let Some(cursor) = &query.page.cursor {
        filter.insert("_id", doc! { "$gt": cursor });
    }
    filter
}

async fn documents(
    collection: &Collection<Document>,
    query: &ProfileAdminQuery,
) -> Result<Vec<Document>, ProfileStoreError> {
    let mut cursor = collection
        .find(admin_filter(query))
        .sort(doc! { "_id": 1 })
        .limit(i64::from(query.page.limit) + 1)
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

pub(in crate::store) async fn list_profiles(
    query: &ProfileAdminQuery,
    sources: [InventorySource<'_>; 3],
) -> Result<ProfilePage<ProfileAdminSummary>, ProfileStoreError> {
    if query.page.limit == 0 || query.page.limit > MAX_PROFILE_PAGE {
        return Err(layer2_core::profiles::ProfileError::new("invalid_page", "limit").into());
    }
    let mut rows = Vec::new();
    for (kind, source) in [
        ProfileKind::Agent,
        ProfileKind::Workspace,
        ProfileKind::Sandbox,
    ]
    .into_iter()
    .zip(sources)
    {
        if query.kind.is_none_or(|filter| kind == filter) {
            append_kind(&mut rows, source.collection, query, source.decode).await?;
        }
    }
    Ok(assemble_page(rows, query.page.limit))
}

pub(in crate::store) fn assemble_page(
    mut rows: Vec<ProfileAdminSummary>,
    limit: u16,
) -> ProfilePage<ProfileAdminSummary> {
    rows.sort_by(|left, right| left.id.cmp(&right.id));
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = has_more.then(|| {
        rows.last()
            .expect("a bounded page has a last profile")
            .id
            .clone()
    });
    ProfilePage { items: rows, next }
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod inventory_tests;
