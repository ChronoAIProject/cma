use cma_core_store::segment_response::rules::{
    read_count_next, read_counter, response_scope, ReadOutcome, ResponseAccess,
};
use vstd::prelude::*;

verus! {
    fn scope(turn: Option<u64>, bound: u64, allowed: bool) {
        let capture = response_scope(ResponseAccess::Capture { turn: Some(4u64) });
        assert(capture.allow_advance); // checks response_scope_rule with segment_response_client::scope in segment_response::only_a_capture_or_a_permitted_binding_may_advance
        assert(capture.turn == Some(4u64));
        let exact = response_scope(ResponseAccess::Exact { turn });
        assert(!exact.allow_advance && exact.turn == turn);
        let command = response_scope(ResponseAccess::Bound { turn: bound, allow_advance: allowed });
        assert(command.turn == Some(bound) && command.allow_advance == allowed);
    }

    fn counter(first: ReadOutcome, second: ReadOutcome) {
        proof! {
            reveal_strlit("bounded"); reveal_strlit("legacy_untrusted"); reveal_strlit("legacy_budget");
            reveal_strlit("legacy_model"); reveal_strlit("failed");
        }
        let budget = read_counter(ReadOutcome::Budget);
        assert(budget.slot == 2); // checks read_counter_rule with segment_response_client::counter in segment_response::each_read_outcome_keeps_its_slot_and_label
        assert(budget.outcome@ == "legacy_budget"@);
        let one = read_counter(first);
        let other = read_counter(second);
        assert(one.slot < 5);
        assert(first != second ==> one.slot != other.slot);
    }

    fn count(value: u64) {
        let full = read_count_next(u64::MAX);
        assert(full == u64::MAX); // checks read_count_next_rule with segment_response_client::count in segment_response::a_full_read_counter_keeps_its_last_value
        let next = read_count_next(value);
        assert(next >= value);
        assert(value < u64::MAX ==> next == value + 1);
    }
}
