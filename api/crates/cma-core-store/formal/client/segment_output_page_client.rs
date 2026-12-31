use cma_core_store::segment_output_page::rules::{
    output_page, page_complete, row_budget, row_matches, OutputPage,
};
use vstd::prelude::*;

verus! {
    fn plan(from: u64, limit: u16, maximum: u16, changes: u64) {
        let excess = output_page(0, 5, 4, 9);
        assert(excess == OutputPage::Invalid); // checks output_page_rule with segment_output_page_client::plan in segment_output_page::page_plans_exact_bounded_prefixes
        let bounded = output_page(3, 4, 4, 5);
        assert(bounded == (OutputPage::Read { end: 5, expected: 2 }));
        if let OutputPage::Read { end, expected } = output_page(from, limit, maximum, changes) {
            assert(0 < expected <= limit as u64);
            assert(end <= changes && end as int == from as int + expected as int);
        }
    }

    fn budget(bytes: usize, added: usize, rows: u64, expected: u64, limit: usize) {
        let extra_row = row_budget(10, 1, 3, 3, 20);
        assert(extra_row.is_none()); // checks output_row_budget_rule with segment_output_page_client::budget in segment_output_page::row_budget_refuses_excess_rows_bytes_and_overflow
        let exact = row_budget(10, 10, 2, 3, 20);
        assert(exact == Some(20usize));
        if let Some(total) = row_budget(bytes, added, rows, expected, limit) {
            assert(total as int == bytes as int + added as int && total <= limit && rows < expected);
        }
    }

    fn identity(ordinal: u64, expected: u64, turn: u64, expected_turn: u64, sequence: u64, through: u64) {
        let wrong_turn = row_matches(5, 5, 8, 9, 11, 11);
        assert(!wrong_turn); // checks output_row_identity_rule with segment_output_page_client::identity in segment_output_page::certified_row_must_keep_its_ordinal_turn_and_bounded_source
        let exact = row_matches(5, 5, 9, 9, 11, 11);
        assert(exact);
        if row_matches(ordinal, expected, turn, expected_turn, sequence, through) {
            assert(ordinal == expected && turn == expected_turn && sequence <= through);
        }
    }

    fn complete(rows: u64, expected: u64, adjacent: bool, start: Option<bool>, end: Option<bool>) {
        let wrong_end = page_complete(3, 3, true, Some(true), Some(false));
        assert(!wrong_end); // checks output_page_complete_rule with segment_output_page_client::complete in segment_output_page::page_requires_exact_rows_connected_transitions_and_required_bookends
        let interior = page_complete(3, 3, true, None, None);
        assert(interior);
        if page_complete(rows, expected, adjacent, start, end) {
            assert(rows == expected && adjacent && start != Some(false) && end != Some(false));
        }
    }
}
