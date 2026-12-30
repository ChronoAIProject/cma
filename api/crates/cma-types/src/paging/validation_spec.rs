verus! {
// The limit has priority. A present cursor is opaque except for emptiness.
pub open spec fn page_result(limit: u32, cursor: Option<&[u8]>,
                             result: Result<(u32, Option<&[u8]>), PageError>) -> bool {
    if limit == 0 || limit > 200 { result == Err(PageError::Limit) }
    else if cursor.is_some() && cursor->Some_0@.len() == 0 { result == Err(PageError::Cursor) }
    else { result == Ok((limit, cursor)) }
}

// The page error survives a simultaneous search error. Trim determines
// blankness only. The 128 byte bound applies to the original search.
pub open spec fn directory_result(limit: u32, cursor: Option<&[u8]>,
                                  text: Option<(usize, usize)>, result: Result<(), DirectoryError>) -> bool {
    match result {
        Err(DirectoryError::Page(e)) => page_result(limit, cursor, Err(e)),
        _ => page_result(limit, cursor, Ok((limit, cursor)))
            && (result == if text.is_some() && ((text->Some_0).0 > 128 || (text->Some_0).1 == 0)
                { Err(DirectoryError::Text) } else { Ok(()) }),
    }
}
}
