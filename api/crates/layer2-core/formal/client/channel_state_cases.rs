use layer2_core::sandbox::channel_usage::{
    channel_state_flags, channel_state_header, channel_timestamp_order, channel_usage_window_order,
};
use vstd::prelude::*;

verus! {

pub fn check_channel_state_header(schema: u16, revision: u64, count: usize, first: bool, changed: bool) {
    let actual = channel_state_header(schema, revision, count, first, changed);
    let empty = channel_state_header(1, 0, 0, false, false);
    let missing_change = channel_state_header(1, 1, 0, false, false);
    let active_empty = channel_state_header(1, 0, 1, false, false);
    let maximum = channel_state_header(1, i64::MAX as u64, 16, true, true);
    let above_count = channel_state_header(1, 1, 17, false, true);
    let above_revision = channel_state_header(1, u64::MAX, 0, false, true);
    assert((actual ==> schema == 1 && count <= 16 && revision <= i64::MAX
        && (revision > 0 ==> changed) && (revision == 0 ==> count == 0 && !first && !changed))
        && empty && maximum && !missing_change && !active_empty && !above_count && !above_revision); // checks channel_state_header_rule with check_channel_state_header in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_validates_the_retained_header_and_exact_usage_window
}

pub fn check_channel_state_flags(revision: u64, count: usize) {
    let actual = channel_state_flags(revision, count);
    let detached = channel_state_flags(3, 0);
    let empty = channel_state_flags(0, 0);
    let attached = channel_state_flags(1, 1);
    assert(actual == (count > 0, revision > 0)
        && detached == (false, true) && empty == (false, false) && attached == (true, true)); // checks channel_state_flags_rule with check_channel_state_flags in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_validates_the_retained_header_and_exact_usage_window
}

pub fn check_channel_timestamp_order(first: u64, last: u64) {
    let actual = channel_timestamp_order(Some(first), Some(last));
    let equal = channel_timestamp_order(Some(9), Some(9));
    let reversed = channel_timestamp_order(Some(9), Some(8));
    let absent = channel_timestamp_order(None, Some(9));
    assert(actual == (first <= last) && equal && !reversed && !absent); // checks channel_timestamp_order_rule with check_channel_timestamp_order in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_validates_the_retained_header_and_exact_usage_window
}

pub fn check_channel_usage_window_order(first: u64, last: u64, minimum: u64, maximum: u64) {
    let actual = channel_usage_window_order(Some(Some(first)), Some(Some(last)), Some(minimum), Some(maximum));
    let unused = channel_usage_window_order(None, None, None, None);
    let tied_bounds = channel_usage_window_order(Some(Some(9)), Some(Some(9)), Some(9), Some(9));
    let malformed = channel_usage_window_order(Some(None), None, Some(8), Some(10));
    let unbounded = channel_usage_window_order(Some(Some(9)), Some(Some(9)), Some(8), None);
    let reversed = channel_usage_window_order(Some(Some(9)), Some(Some(8)), Some(8), Some(10));
    assert(actual == (minimum <= first <= last <= maximum)
        && unused && tied_bounds && !malformed && !unbounded && !reversed); // checks channel_usage_window_order_rule with check_channel_usage_window_order in sandbox::store::memory::agent_admission_tests::channel_usage::channel_state_validates_the_retained_header_and_exact_usage_window
}

}
