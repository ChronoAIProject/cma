use cma_sandbox_domain::store::runtime_activity::{activity_window_is_current, valid_capture_interval};
use vstd::prelude::*;

verus! {

pub fn check_capture_interval(start: i64, completed: i64) {
    let exact = valid_capture_interval(1, 5_001);
    let late = valid_capture_interval(1, 5_002);
    assert(exact && !late); // checks capture_interval_rule with check_capture_interval in store_cases::activity_window_respects_uncertainty_and_checked_time
    let reversed = valid_capture_interval(2, 1);
    let epoch = valid_capture_interval(0, 0);
    assert(!reversed && !epoch);
    let result = valid_capture_interval(start, completed);
    assert(result <==> 0 < start <= completed && completed as int - start as int <= 5_000);
}

pub fn check_activity_window(first_end: i64, last_start: i64, last_end: i64, uncertainty: u32, at: i64) {
    let exact = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_031_000);
    let stale = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_031_001);
    assert(exact && !stale); // checks activity_window_rule with check_activity_window in store_cases::activity_window_respects_uncertainty_and_checked_time
    let short = activity_window_is_current(100_001, 1_002_000, 1_003_000, 1_000, 1_004_000);
    let early = activity_window_is_current(100_000, 1_002_000, 1_003_000, 1_000, 1_003_999);
    let overflow = activity_window_is_current(1, i64::MAX - 1, i64::MAX, 1, i64::MAX);
    assert(!short && !early && !overflow);
    let result = activity_window_is_current(first_end, last_start, last_end, uncertainty, at);
    assert(result ==> last_start as int >= first_end as int + 900_000 + 2 * uncertainty as int);
    assert(result ==> last_end as int + uncertainty as int <= at as int);
    assert(result ==> at as int <= last_start as int + 30_000 - uncertainty as int);
}

}
