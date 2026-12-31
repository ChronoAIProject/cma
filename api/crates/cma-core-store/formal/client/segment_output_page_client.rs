use cma_core_store::segment_output_page::rules::{
    observed_page_complete, output_cursor, output_page, output_row, page_bookends, page_complete, row_budget,
    row_matches, totals_match, OutputCursor, OutputPage, OutputRow, OutputTotals, OutputTransition,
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

    fn cursor(from: u64, limit: u16, maximum: u16, changes: u64) {
        let short = output_cursor(6, 8, 8, 8);
        assert(match short { OutputCursor::Read(plan) => plan.batch_size == 9, _ => false }); // checks output_cursor_rule with segment_output_page_client::cursor in segment_output_page::cursor_probes_one_extra_row_with_the_requested_batch
        let invalid = output_cursor(8, 9, 8, 8);
        assert(invalid == OutputCursor::Invalid);
        let empty = output_cursor(8, 8, 8, 8);
        assert(empty == OutputCursor::Empty);
        if let OutputCursor::Read(plan) = output_cursor(from, limit, maximum, changes) {
            assert(plan.first == from as i64 && plan.exclusive == plan.end as i64);
            assert(plan.end as int == from as int + plan.expected as int);
            assert(plan.row_limit as int == plan.expected as int + 1);
            assert(plan.batch_size as int == limit as int + 1);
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

    fn compare_totals(actual: Option<OutputTotals>, recorded: OutputTotals) {
        let exact = totals_match(Some([4, 2, 1, 1, 1, 4, 1, 16]), [4, 2, 1, 1, 1, 4, 1, 16]);
        assert(exact);
        let other_open_bytes = totals_match(Some([4, 2, 1, 1, 1, 4, 1, 15]), [4, 2, 1, 1, 1, 4, 1, 16]);
        assert(!other_open_bytes); // checks output_totals_match_rule with segment_output_page_client::compare_totals in segment_output_page::required_totals_compare_every_counter
        let matches = totals_match(actual, recorded);
        assert(matches <==> actual.is_some() && actual.unwrap()@ =~= recorded@);
    }

    fn bookends(
        from: u64, end: u64, changes: u64,
        first: Option<OutputTotals>, last: Option<OutputTotals>, captured: OutputTotals,
    ) {
        let wrong_tail = page_bookends(3, 8, 8, None, None, [0, 0, 0, 0, 0, 0, 0, 0]);
        assert(wrong_tail.1 == Some(false)); // checks output_page_bookends_rule with segment_output_page_client::bookends in segment_output_page::only_initial_and_terminal_pages_require_their_bookends
        let middle = page_bookends(3, 7, 8, None, None, [0, 0, 0, 0, 0, 0, 0, 0]);
        assert(middle == (None, None));
        let whole = page_bookends(0, 8, 8, Some([0, 0, 0, 0, 0, 0, 0, 0]), Some([2, 2, 2, 2, 2, 2, 2, 2]), [2, 2, 2, 2, 2, 2, 2, 2]);
        assert(whole == (Some(true), Some(true)));

        let (start, tail) = page_bookends(from, end, changes, first, last, captured);
        assert(start.is_some() <==> from == 0);
        assert(tail.is_some() <==> end == changes);
        assert(from == 0 ==> (start == Some(true) <==> first.is_some() && first.unwrap()@ =~= seq![0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64, 0u64]));
        assert(end == changes ==> (tail == Some(true) <==> last.is_some() && last.unwrap()@ =~= captured@));
    }

    fn observed(observations: &[OutputTransition], expected: u64, from: u64, end: u64, changes: u64, captured: OutputTotals) {
        let first = OutputTransition { before: [0, 0, 0, 0, 0, 0, 0, 0], after: [1, 1, 1, 1, 1, 1, 1, 1] };
        let next = OutputTransition { before: [1, 1, 1, 1, 1, 1, 1, 1], after: [2, 2, 2, 2, 2, 2, 2, 2] };
        let after_gap = OutputTransition { before: [3, 3, 3, 3, 3, 3, 3, 3], after: [4, 4, 4, 4, 4, 4, 4, 4] };
        let gap = observed_page_complete(&[first, after_gap], 2, 0, 2, 2, [4, 4, 4, 4, 4, 4, 4, 4]);
        assert(!gap); // checks output_observed_page_rule with segment_output_page_client::observed in segment_output_page::observed_page_checks_neighbors_in_cursor_order
        let exact = observed_page_complete(&[first, next], 2, 0, 2, 2, [2, 2, 2, 2, 2, 2, 2, 2]);
        assert(exact);
        let accepted = observed_page_complete(observations, expected, from, end, changes, captured);
        if accepted {
            assert(observations@.len() == expected);
            assert forall|i: int| 0 < i < observations@.len() implies
                (#[trigger] observations@[i]).before@ =~= observations@[i - 1].after@ by {};
        }
    }

    fn row(from: u64, bytes: usize, added: usize, rows: u64, expected: u64, limit: usize) {
        let third = output_row(7, 10, 5, 2, 3, 20);
        assert(third == Some(OutputRow { bytes: 15, ordinal: 9 })); // checks output_row_rule with segment_output_page_client::row in segment_output_page::an_admitted_row_takes_the_next_ordinal
        let excess = output_row(7, 10, 5, 3, 3, 20);
        let overflow = output_row(u64::MAX, 10, 5, 1, 3, 20);
        assert(excess.is_none() && overflow.is_none());
        if let Some(row) = output_row(from, bytes, added, rows, expected, limit) {
            assert(row.ordinal as int == from as int + rows as int && row.bytes <= limit);
        }
    }
}
