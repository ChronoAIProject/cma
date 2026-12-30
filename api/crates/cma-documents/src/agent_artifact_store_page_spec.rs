verus! {

pub open spec fn artifact_store_page_result(
    limit: u16,
    cursor: Option<&str>,
    result: ArtifactStorePage<'_>,
) -> bool {
    result.take as int == limit as int + 1 && result.cursor == cursor
}

pub open spec fn artifact_store_row_matches_result(
    same_binding: bool,
    id: &str,
    cursor: Option<&str>,
    result: bool,
) -> bool {
    result == (same_binding && (
        cursor is None || crate::rules::after_cursor_result(
            vstd::utf8::encode_utf8(id@),
            vstd::utf8::encode_utf8(cursor->Some_0@),
            true,
        )
    ))
}

}
