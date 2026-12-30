use cma_core_store::segment_response_suffix::rules::{
    suffix_admission, suffix_boundary, suffix_range, within_budget, SuffixAdmission, SuffixRange,
};
use vstd::prelude::*;

verus! {
    fn check_admission(enabled: bool, turn: Option<u64>, tail: Option<(&str, u64, u64)>,
        through: u64, agent: &str, head: u64)
    {
        let unchanged = suffix_admission(true, Some(7), Some(("agt", 9, 42u64)), 10, "agt", 10);
        assert(unchanged == SuffixAdmission::Conflict); // checks suffix_admission_rule with segment_response_suffix_client::check_admission in segment_response_suffix::suffix_requires_a_same_agent_tail_and_later_head
        let advanced = suffix_admission(true, Some(7), Some(("agt", 9, 42u64)), 10, "agt", 11);
        assert(advanced == (SuffixAdmission::Extend { turn: 7, after: 8, tail: 42u64 }));
        if let SuffixAdmission::Extend { turn: accepted, after, tail: retained } =
            suffix_admission(enabled, turn, tail, through, agent, head)
        {
            assert(enabled && turn == Some(accepted) && tail.is_some() && through < head);
            assert(tail.unwrap().0@ == agent@ && retained == tail.unwrap().2);
            assert(after as int + 1 == tail.unwrap().1 as int);
        }
    }

    fn check_range(turn: u64, tail: u64, starts: bool, head: u64, distance: u64) {
        let exact = suffix_range(7, 9, false, 9, 4);
        assert(exact == SuffixRange::Lookup(9)); // checks suffix_range_rule with segment_response_suffix_client::check_range in segment_response_suffix::next_turn_lookup_stays_inside_the_certified_budget
        let beyond = suffix_range(7, 10, false, 12, 2);
        assert(beyond == SuffixRange::Fallback);
        if let SuffixRange::Lookup(bound) = suffix_range(turn, tail, starts, head, distance) {
            assert(tail <= bound <= head);
            assert(bound as int <= turn as int + distance as int);
        }
    }

    fn check_boundary(next: Option<u64>, bound: u64, head: u64) {
        let partial = suffix_boundary(None, 9, 10);
        assert(partial.is_none()); // checks suffix_boundary_rule with segment_response_suffix_client::check_boundary in segment_response_suffix::absence_in_a_partial_lookup_cannot_end_the_response
        let complete = suffix_boundary(None, 9, 9);
        assert(complete == Some(9u64));
        let result = suffix_boundary(next, bound, head);
        if next.is_none() && result.is_some() {
            assert(bound == head && result == Some(head));
        }
    }

    fn check_budget(rows: usize, bytes: usize, row_limit: usize, byte_limit: usize) {
        let too_many_bytes = within_budget(20, 1025, 20, 1024);
        assert(!too_many_bytes); // checks suffix_budget_rule with segment_response_suffix_client::check_budget in segment_response_suffix::both_output_budgets_include_the_exact_limit
        let exact = within_budget(20, 1024, 20, 1024);
        assert(exact);
        let result = within_budget(rows, bytes, row_limit, byte_limit);
        assert(result == (rows <= row_limit && bytes <= byte_limit));
    }
}
