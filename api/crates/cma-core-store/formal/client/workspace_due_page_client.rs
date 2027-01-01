use cma_core_store::workspace_worker_store::due_page::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_page_has_its_bounds(maximum: u16)
        requires 0 < maximum < 65535,
    {
        let one = due_page_limit(1, maximum);
        let full = due_page_limit(maximum, maximum);
        let empty = due_page_limit(0, maximum);
        let above = due_page_limit(maximum + 1, maximum);
        assert(one == Some(1u16) && full == Some(maximum) && empty is None && above is None); // checks due_page_limit_rule as due-page-limit with workspace_due_page_client::a_page_has_its_bounds in workspace_due_page::a_due_page_keeps_its_bounds_and_position
    }

    pub fn a_later_page_reads_the_rows(ready_at: &str, id: &str) {
        let first = search_starts_over(None);
        let later = search_starts_over(Some((ready_at, id)));
        assert(first && !later); // checks due_page_start_rule as due-page-start with workspace_due_page_client::a_later_page_reads_the_rows in workspace_due_page::a_due_page_keeps_its_bounds_and_position
    }

    pub fn a_short_page_ends_the_search() {
        let last = row_fills_the_page(1, 2);
        let first = row_fills_the_page(0, 2);
        let single = row_fills_the_page(0, 1);
        let unbounded = row_fills_the_page(0, 0);
        assert(last && !first && single && !unbounded); // checks due_page_end_rule as due-page-end with workspace_due_page_client::a_short_page_ends_the_search in workspace_due_page::a_due_page_keeps_its_bounds_and_position
    }

    pub fn only_a_search_from_the_start_ends_without_a_read(ready_at: &str, id: &str) {
        let empty = search_is_empty(None, true);
        let unknown = search_is_empty(None, false);
        let later = search_is_empty(Some((ready_at, id)), true);
        assert(empty && !unknown && !later); // checks due_page_empty_rule with workspace_due_page_client::only_a_search_from_the_start_ends_without_a_read in workspace_due_page::a_due_page_keeps_its_bounds_and_position
    }
}
