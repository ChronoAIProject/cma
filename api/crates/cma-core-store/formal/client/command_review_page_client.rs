use cma_core_store::command_review_page::rules::*;
use vstd::prelude::*;

verus! {
    fn scan_window(maximum: u16, limit: usize, after: u64) {
        let exact = scan(4, 4, i64::MAX as u64);
        assert(exact == Some((i64::MAX, 5i64))); // checks review_scan_rule with command_review_page_client::scan_window in command_review_page::one_lookahead_row_preserves_the_maximum_signed_cursor
        let beyond = scan(4, 5, 0);
        assert(beyond.is_none());
        if let Some((cursor, count)) = scan(maximum, limit, after) {
            assert(cursor as int == after as int && count as int == limit as int + 1);
            assert(0 < limit <= maximum as usize);
        }
    }

    fn eligibility(terminal: bool, dispatched: bool, marked: bool) {
        let closed = eligible(true, true, true);
        assert(!closed); // checks review_eligible_rule with command_review_page_client::eligibility in command_review_page::only_open_dispatched_and_marked_commands_are_visible
        let open = eligible(false, true, true);
        assert(open);
        if eligible(terminal, dispatched, marked) {
            assert(!terminal && dispatched && marked);
        }
    }

    fn operation(saved: Option<i64>, live: Option<u64>) {
        let foreign = exact_operation(Some(7), Some(8));
        assert(!foreign); // checks review_operation_rule with command_review_page_client::operation in command_review_page::marker_must_name_the_exact_dispatched_operation
        let exact = exact_operation(Some(7), Some(7));
        assert(exact);
        if exact_operation(saved, live) {
            assert(saved.is_some() && live.is_some());
            assert(saved.unwrap() as int == live.unwrap() as int);
        }
    }

    fn resume_cursor(scanned: usize, limit: usize, last: Option<u64>) {
        let more = resume(5, 4, Some(17));
        assert(more == Some(17u64)); // checks review_resume_rule with command_review_page_client::resume_cursor in command_review_page::lookahead_skips_filtered_rows_using_the_last_scanned_order
        let exhausted = resume(4, 4, Some(17));
        assert(exhausted.is_none());
        if let Some(order) = resume(scanned, limit, last) {
            assert(scanned > limit && last == Some(order));
        }
    }
}
