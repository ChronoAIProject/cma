verus! {
pub open spec fn query_limit_result(query: &DocumentQuery, result: usize) -> bool {
    result == if query.limit is Some { query.limit->Some_0 as usize } else { 25 }
}

pub open spec fn query_fields_result(query: &DocumentQuery, result: Result<(), DocumentError>) -> bool {
    let cursor = query.cursor is None || crate::rules::id_bytes_result(vstd::utf8::encode_utf8(query.cursor->Some_0@), b"doc_"@, true);
    let text = query.q is None || (vstd::utf8::encode_utf8(query.q->Some_0@).len() <= 160
        && !crate::rules::has_control(query.q->Some_0@, query.q->Some_0@.len() as int));
    let scope = query.scope is None || query.scope->Some_0@ == "all"@
        || query.scope->Some_0@ == "owned"@ || query.scope->Some_0@ == "shared"@;
    let valid = 1 <= query.limit.unwrap_or(25) <= 50 && cursor && text && scope;
    result == if valid { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn listing_projection_result(row: DocumentListing, subject: &str, result: Result<DocumentView,DocumentError>) -> bool {
    crate::rules::listing_view_result(row.metadata,row.shares@,subject,result)
}

pub open spec fn listed_owner_visibility_result(
    row: DocumentListing,
    subject: &str,
    erasing: bool,
    result: Result<Option<DocumentView>, DocumentError>,
) -> bool {
    if erasing {
        result == Ok(None)
    } else {
        exists|view: Result<DocumentView, DocumentError>|
            #[trigger] listing_projection_result(row, subject, view)
            && crate::rules::visible_listing_result(false, view, result)
    }
}

pub open spec fn listed_ids(rows: Seq<DocumentListing>, ids: Seq<&str>) -> bool {
    ids.len() <= rows.len() && forall|i:int| 0 <= i < ids.len() ==> #[trigger] ids[i]@ == rows[i].metadata.id@
}

pub open spec fn listing_page_result(rows: Seq<DocumentListing>, limit: usize, result: Result<(Vec<DocumentListing>, Option<String>),DocumentError>) -> bool {
    match result {
        Err(error) => error == DocumentError::Corrupt && (limit == 0 || rows.len() > limit as int + 1),
        Ok((page, cursor)) => {
            &&& limit > 0 && rows.len() <= limit as int + 1
            &&& page@ == rows.take(if rows.len() < limit { rows.len() as int } else { limit as int })
            &&& (cursor is Some) == (rows.len() > limit)
            &&& cursor is Some ==> cursor->Some_0@ == rows[limit as int-1].metadata.id@
        },
    }
}
}
