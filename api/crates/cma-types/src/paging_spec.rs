verus! {
// The default size is 50. A new scan starts before the first item.
pub open spec fn first_page(page: PageRequest) -> bool {
    page.limit == 50 && page.cursor.is_none()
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

pub use page_refusal::paging_refusal_text;
pub use validation::*;
