verus! {
pub open spec fn directory_query_validation(query: &DirectoryQuery, result: Result<(), CoreError>) -> bool {
    let refusal = if !(1 <= query.page.limit <= 200) {
        Some("page limit must be between 1 and 200"@)
    } else if query.page.cursor.is_some() && vstd::utf8::encode_utf8((query.page.cursor->Some_0)@).len() == 0 {
        Some("page cursor must not be empty"@)
    } else if query.text.is_some() && {
        let text = (query.text->Some_0)@;
        vstd::utf8::encode_utf8(text).len() > 128 || !crate::text::has_non_whitespace(text)
    } {
        Some("directory text must contain between 1 and 128 bytes"@)
    } else {
        None
    };
    match (refusal, result) {
        (None, Ok(())) => true,
        (Some(text), Err(CoreError::InvalidRequest(message))) => message@ == text,
        _ => false,
    }
}
}
