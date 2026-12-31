use cma_core_store::agent_commands::command_review_bounds::review_page_bounds;
use layer2_core::sandbox::agent_io::MAX_COMMAND_REVIEW_PAGE;

#[test]
fn review_bounds_preserve_cursor_and_lookahead() {
    let cap = MAX_COMMAND_REVIEW_PAGE;
    assert_eq!(review_page_bounds(0, 1, cap), Some((0, 2)));
    assert_eq!(
        review_page_bounds(i64::MAX as u64, 4, cap),
        Some((i64::MAX, 5))
    );
    assert_eq!(review_page_bounds(0, 0, cap), None);
    assert_eq!(review_page_bounds(0, 5, cap), None);
    assert_eq!(review_page_bounds(i64::MAX as u64 + 1, 1, cap), None);
    assert_eq!(review_page_bounds(39, 2, 2), Some((39, 3)));
    assert_eq!(review_page_bounds(39, 3, 2), None);
}
