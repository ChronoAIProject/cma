use cma_usage::{receipt_history_position, receipt_window_query};
use vstd::prelude::*;

verus! {

pub fn check_signed_lookup() {
    let zero = receipt_window_query(0);
    assert(zero matches Some(plan) && plan.point_ms == 0 && plan.legacy_second == 0);
    assert(zero matches Some(plan) && plan.earliest_start_ms == -900_000); // checks receipt_window_query_rule as receipt_signed_lookup with check_signed_lookup in measured_receipt_query_preserves_signed_filter_and_newest_position
    let next = receipt_window_query(1_001);
    assert(next matches Some(plan) && plan.point_ms == 1_001 && plan.legacy_second == 1);
    let overflow = receipt_window_query(u64::MAX);
    assert(overflow is None);
}

pub fn check_latest_matching_history() {
    let mut history = Vec::new();
    history.push(1u64);
    history.push(2);
    history.push(1);
    history.push(4);
    assert(history@ =~= seq![1u64, 2u64, 1u64, 4u64]);
    let exact = receipt_history_position(history.as_slice(), Some(1));
    assert(exact == Some(2)) by { // checks receipt_history_position_rule as receipt_history_position with check_latest_matching_history in measured_receipt_query_preserves_signed_filter_and_newest_position
        assert(history@[2] == 1);
        assert(history@[3] == 4);
    };
    let latest = receipt_history_position(history.as_slice(), None);
    assert(latest == Some(3)) by {
        assert(history@[3] == 4);
    };
    let missing = receipt_history_position(history.as_slice(), Some(5));
    assert(missing is None);
}

}
