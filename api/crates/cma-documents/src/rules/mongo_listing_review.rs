use super::{option_text_equal, DocumentError, DocumentView};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mongo_listing_review_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedListing {
    Owned,
    SharedExcludingOwner,
    OwnedOrShared,
}

/// Rule — Select owned, shared excluding owned, or both for the validated scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_listing_result(scope, result)))]
pub fn indexed_listing(scope: Option<&str>) -> IndexedListing {
    if option_text_equal(scope, Some("owned")) {
        IndexedListing::Owned
    } else if option_text_equal(scope, Some("shared")) {
        IndexedListing::SharedExcludingOwner
    } else {
        IndexedListing::OwnedOrShared
    }
}

/// Rule — Only a nonempty supplied query becomes a literal search.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listing_search_result(search, result)))]
pub fn listing_search(search: Option<&str>) -> Option<&str> {
    match search {
        Some(text) if !text.is_empty() => Some(text),
        _ => None,
    }
}

/// Rule — The indexed row must preserve the decoded ID, owner and representable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_listing_identity_result(version, id, owner, revision, listing, result)))]
pub fn indexed_listing_identity(
    version: Option<i64>,
    id: Option<&str>,
    owner: Option<&str>,
    revision: Option<i64>,
    listing: &DocumentView,
) -> Result<(), DocumentError> {
    let expected_revision = if listing.revision <= i64::MAX as u64 {
        Some(listing.revision as i64)
    } else {
        None
    };
    if version == Some(1)
        && option_text_equal(id, Some(listing.id.as_str()))
        && option_text_equal(owner, Some(listing.owner_subject.as_str()))
        && revision == expected_revision
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct IndexedListingQuery<'a> {
    pub subject: &'a str,
    pub scope: IndexedListing,
    pub strictly_after: Option<&'a str>,
    pub search: Option<&'a str>,
    pub fetch: i64,
}

/// Rule — Keep the original subject, strict cursor and literal search, and request one lookahead row.
#[expect(
    clippy::manual_map,
    reason = "Verus checks the option projections directly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures indexed_listing_query_result(subject, query, result)))]
pub fn indexed_listing_query<'a>(
    subject: &'a str,
    query: &'a crate::document_artifacts::DocumentQuery,
) -> IndexedListingQuery<'a> {
    let scope = match &query.scope {
        Some(value) => Some(value.as_str()),
        None => None,
    };
    let strictly_after = match &query.cursor {
        Some(value) => Some(value.as_str()),
        None => None,
    };
    let search = match &query.q {
        Some(value) => Some(value.as_str()),
        None => None,
    };
    IndexedListingQuery {
        subject,
        scope: indexed_listing(scope),
        strictly_after,
        search: listing_search(search),
        fetch: query.limit() as i64 + 1,
    }
}
