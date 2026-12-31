use cma_agent_manager::{
    acquire_foreground, background_capacity_valid, release_foreground, reservation_release,
};
use vstd::prelude::*;

verus! {

pub fn check_capacity(capacity: usize) {
    let admitted = background_capacity_valid(capacity);
    assert(admitted == (capacity != 0)); // checks background_capacity_rule as background_capacity_rule with background_accounting_client::check_capacity in background_boundary::zero_capacity_is_refused_before_starting_work
    let zero = background_capacity_valid(0);
    let one = background_capacity_valid(1);
    assert(!zero && one);
}

pub fn check_foreground_acquire(current: usize) {
    let next = acquire_foreground(current);
    let ghost correct = match next {
        Some(count) => count as int - 1 == current as int,
        None => current == usize::MAX,
    };
    assert(correct); // checks acquire_foreground_rule as acquire_foreground_rule with background_accounting_client::check_foreground_acquire in background_boundary::foreground_guard_counts_each_acquisition_and_release
    let first = acquire_foreground(0);
    let overflow = acquire_foreground(usize::MAX);
    assert(first == Some(1) && overflow is None);
}

pub fn check_foreground_release(current: usize) {
    let next = release_foreground(current);
    let ghost correct = match next {
        Some(count) => count as int + 1 == current as int,
        None => current == 0,
    };
    assert(correct); // checks release_foreground_rule as release_foreground_rule with background_accounting_client::check_foreground_release in background_boundary::foreground_guard_counts_each_acquisition_and_release
    let released = release_foreground(1);
    let extra_release = release_foreground(0);
    assert(released == Some(0) && extra_release is None);
}

pub fn check_release(reserved: usize, returned: usize) {
    let remaining = reservation_release(reserved, returned);
    let ghost correct = match remaining {
        Some(count) => count as int == reserved as int - returned as int,
        None => reserved < returned,
    };
    assert(correct); // checks reservation_release_rule as reservation_release_rule with background_accounting_client::check_release in reservations_leave_one_shared_slot_until_a_lane_drops
    let released = reservation_release(3, 2);
    let all = reservation_release(1, 1);
    let too_many = reservation_release(1, 2);
    assert(released == Some(1) && all == Some(0) && too_many is None);
}
}
