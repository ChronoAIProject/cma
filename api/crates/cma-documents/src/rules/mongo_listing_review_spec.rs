verus! {
pub open spec fn indexed_listing_result(scope: Option<&str>, result: IndexedListing) -> bool {
    &&& (result is Owned) == (scope is Some && scope->Some_0@ == "owned"@)
    &&& (result is SharedExcludingOwner) == (scope is Some && scope->Some_0@ == "shared"@)
}

pub open spec fn listing_search_result(search: Option<&str>, result: Option<&str>) -> bool {
    let present = search is Some && search->Some_0@.len() > 0;
    result == if present { search } else { None }
}

pub open spec fn indexed_listing_identity_result(version: Option<i64>, id: Option<&str>, owner: Option<&str>, revision: Option<i64>, listing: &DocumentView, result: Result<(), DocumentError>) -> bool {
    let matching_revision = if listing.revision > 9_223_372_036_854_775_807 {
        revision is None
    } else {
        revision is Some && revision->Some_0 == listing.revision
    };
    let valid = version == Some(1) && id is Some && id->Some_0@ == listing.id@
        && owner is Some && owner->Some_0@ == listing.owner_subject@ && matching_revision;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn indexed_listing_query_result(
    subject: &str,
    query: &crate::document_artifacts::DocumentQuery,
    result: IndexedListingQuery<'_>,
) -> bool {
    &&& result.subject@ == subject@
    &&& (result.scope is Owned) == (query.scope is Some && query.scope->Some_0@ == "owned"@)
    &&& (result.scope is SharedExcludingOwner) == (query.scope is Some && query.scope->Some_0@ == "shared"@)
    &&& (result.strictly_after is None) == (query.cursor is None)
    &&& result.strictly_after is Some ==> result.strictly_after->Some_0@ == query.cursor->Some_0@
    &&& (result.search is Some) == (query.q is Some && query.q->Some_0@.len() > 0)
    &&& result.search is Some ==> result.search->Some_0@ == query.q->Some_0@
    &&& result.fetch as int == query.limit.unwrap_or(25) as int + 1
}
}
