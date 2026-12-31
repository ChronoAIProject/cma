use cma_usage::allocated_projection_rules::*;
use vstd::prelude::*;

verus! {

pub fn scans_the_original_incomplete_page() {
    let page = projection_page("capture-A");
    assert(page.after@ == "capture-A"@ && !page.complete && page.limit == 32); // checks projection_page_rule as projection_page with allocated_projection_rules::scans_the_original_incomplete_page in allocated_projection::allocated_projection_keeps_the_page_and_cursor_contract
}

pub fn advances_past_an_individual_error() {
    let failed = projection_row("capture-B", &Err::<bool, u64>(5));
    assert(failed.after@ == "capture-B"@ && failed.held); // checks projection_row_rule as projection_row with allocated_projection_rules::advances_past_an_individual_error in allocated_projection::allocated_projection_keeps_the_page_and_cursor_contract
    let already_done = projection_row("capture-C", &Ok::<bool, u64>(false));
    assert(already_done.after@ == "capture-C"@ && !already_done.held);
}

pub fn keeps_the_cursor_after_a_failed_scan() {
    let stalled = projection_next_cursor(Err::<&str, u64>(8));
    let empty = projection_next_cursor(Ok::<&str, u64>(""));
    let scanned = projection_next_cursor(Ok::<&str, u64>("capture-D"));
    assert(stalled.is_none() && empty == Some("") && scanned == Some("capture-D")); // checks projection_next_cursor_rule as projection_next_cursor with allocated_projection_rules::keeps_the_cursor_after_a_failed_scan in allocated_projection::allocated_projection_keeps_the_page_and_cursor_contract
}

}
