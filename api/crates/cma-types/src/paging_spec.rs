verus! {
// The default size is 50. A new scan starts before the first item.
pub open spec fn first_page(page: PageRequest) -> bool {
    page.limit == 50 && page.cursor.is_none()
}

pub open spec fn paging_core_refusal(error: validation::PageError, result: crate::CoreError) -> bool {
    match result {
        crate::CoreError::InvalidRequest(text) => match error {
            validation::PageError::Limit => text@ == "page limit must be between 1 and 200"@,
            validation::PageError::Cursor => text@ == "page cursor must not be empty"@,
        },
        _ => false,
    }
}

pub open spec fn page_request_result(limit: u32, cursor: Option<String>, result: Result<PageRequest, crate::CoreError>) -> bool {
    let limit_ok = 1 <= limit <= 200;
    let cursor_ok = match cursor { Some(text) => vstd::utf8::encode_utf8(text@).len() > 0, None => true };
    match result {
        Ok(page) => limit_ok && cursor_ok && page.limit == limit && page.cursor == cursor,
        Err(error) => {
            &&& !limit_ok ==> paging_core_refusal(validation::PageError::Limit, error)
            &&& limit_ok && !cursor_ok ==> paging_core_refusal(validation::PageError::Cursor, error)
            &&& !limit_ok || !cursor_ok
        },
    }
}

// Page::new preserves the supplied order, duplicates and opaque continuation.
pub open spec fn same_page<T>(items: Vec<T>, cursor: Option<String>, page: Page<T>) -> bool {
    page.items@ == items@ && page.next_cursor == cursor
}

pub open spec fn paging_refusal_message(error: validation::PageError, message: &str) -> bool {
    MAX_PAGE_SIZE == 200 && match error {
        validation::PageError::Limit => message@ == "page limit must be between 1 and 200"@,
        validation::PageError::Cursor => message@ == "page cursor must not be empty"@,
    }
}
}

pub use page_refusal::{page_error, paging_refusal_text};
pub use validation::*;
