use cma_conversation_domain::source_cache::{
    cacheable_page, evicts_cached_page, MAX_CACHED_BYTES, MAX_CACHED_PAGES, MAX_PAGE_BYTES,
    MAX_PAGE_ROWS,
};

#[test]
fn kept_pages_stay_within_both_limits() {
    assert!(!evicts_cached_page(0, 0, 0));
    assert!(!evicts_cached_page(
        MAX_CACHED_BYTES - 1,
        1,
        MAX_CACHED_PAGES - 1
    ));
    assert!(evicts_cached_page(MAX_CACHED_BYTES, 1, 1));
    assert!(evicts_cached_page(0, 1, MAX_CACHED_PAGES));
    assert!(evicts_cached_page(0, usize::MAX, 0));

    assert!(cacheable_page(MAX_PAGE_BYTES, MAX_PAGE_ROWS));
    assert!(!cacheable_page(MAX_PAGE_BYTES + 1, 1));
    assert!(!cacheable_page(1, MAX_PAGE_ROWS + 1));
}
