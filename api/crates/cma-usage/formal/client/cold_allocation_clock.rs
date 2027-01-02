use cma_usage::cold_allocation_clock::logged_micros;
use vstd::prelude::*;

verus! {

fn check_logged_micros() {
    let max = logged_micros(u64::MAX as u128);
    assert(max == u64::MAX); // checks logged_micros_rule as export_logged_micros with check_logged_micros in cold_allocation_clock::logs_microseconds_with_the_original_width
    let rollover = logged_micros(18_446_744_073_709_551_616);
    let next = logged_micros(18_446_744_073_709_551_617);
    assert(rollover == 0 && next == 1);
}
}
