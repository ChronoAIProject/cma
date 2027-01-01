use cma_core_store::agent_capacity_recovery::source::rules::*;
use vstd::prelude::*;

verus! {

fn one_position_has_one_row() {
    let one = [7u64];
    let two = [7u64, 8u64];
    let none: [u64; 0] = [];
    let anchor = single_anchor(&one);
    let doubled = single_anchor(&two);
    let missing = single_anchor(&none);
    assert(anchor is Some && *anchor->0 == 7u64 && doubled is None && missing is None); // checks recovery_anchor_rule with recovery_source_client::one_position_has_one_row in recovery_source::one_position_has_one_row
}

fn a_receipt_ends_with_two_rows() {
    let short = terminal_rows(1);
    let pair = terminal_rows(2);
    let long = terminal_rows(9);
    assert(short is None && pair == Some((0usize, 1usize)) && long == Some((7usize, 8usize))); // checks recovery_terminal_rows_rule with recovery_source_client::a_receipt_ends_with_two_rows in recovery_source::a_receipt_ends_with_two_rows
}

} // verus!
