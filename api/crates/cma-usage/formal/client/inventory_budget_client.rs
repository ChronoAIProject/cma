use cma_usage::inventory_budget::{charge_row, scan_progress};
use vstd::prelude::*;

verus! {

pub fn check_charge_boundaries() {
    let exact = charge_row(20, 12, 32);
    assert(exact == Some(32)); // checks charge_row_rule as inventory_charge_row with inventory_budget_client::check_charge_boundaries in inventory_budget::tests::scan_preserves_exact_limits_and_confirmed_exhaustion
    let beyond = charge_row(20, 13, 32);
    assert(beyond.is_none());
    let overflow = charge_row(usize::MAX, 1, usize::MAX);
    assert(overflow.is_none());
    let zero = charge_row(usize::MAX, 0, usize::MAX);
    assert(zero == Some(usize::MAX));
}

pub fn check_scan_progress() {
    let end = scan_progress(true, 2, 2);
    assert(end is Complete);
    let unconfirmed = scan_progress(false, 2, 2);
    assert(unconfirmed is Limit); // checks scan_progress_rule as inventory_scan_progress with inventory_budget_client::check_scan_progress in inventory_budget::tests::scan_preserves_exact_limits_and_confirmed_exhaustion
    let room = scan_progress(false, 1, 2);
    assert(room is Continue);
}

}
