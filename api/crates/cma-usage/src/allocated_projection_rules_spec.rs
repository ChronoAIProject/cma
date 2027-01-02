verus! {

pub open spec fn projection_page_rule(after: &str, page: ProjectionPage<'_>) -> bool {
    page.after@ == after@ && !page.complete && page.limit == 32
}

pub open spec fn projection_row_rule<E>(id: &str, result: &Result<bool, E>, row: ProjectionRow<'_>) -> bool {
    row.after@ == id@ && row.held == (result is Err)
}

pub open spec fn projection_next_cursor_rule<T, E>(result: Result<T, E>, next: Option<T>) -> bool {
    match next {
        Some(after) => result == Ok(after),
        None => result is Err,
    }
}

}
