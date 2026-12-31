use cma_usage::allocated_projection_rules::{
    projection_next_cursor, projection_page, projection_row,
};

#[test]
fn allocated_projection_keeps_the_page_and_cursor_contract() {
    let page = projection_page("capture-A");
    assert_eq!(
        (page.after, page.complete, page.limit),
        ("capture-A", false, 32)
    );
    let failed = projection_row("capture-B", &Err::<bool, _>("unavailable"));
    assert_eq!((failed.after, failed.held), ("capture-B", true));
    let already_done = projection_row("capture-C", &Ok::<_, ()>(false));
    assert_eq!(
        (already_done.after, already_done.held),
        ("capture-C", false)
    );
    assert_eq!(
        projection_next_cursor(Err::<String, _>("unavailable")),
        None
    );
    assert_eq!(projection_next_cursor(Ok::<_, ()>("")), Some(""));
    assert_eq!(
        projection_next_cursor(Ok::<_, ()>("capture-D")),
        Some("capture-D")
    );
}
