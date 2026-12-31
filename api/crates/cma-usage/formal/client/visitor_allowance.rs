use cma_usage::visitor_day_bounds;
use vstd::prelude::*;

verus! {

fn visitor_reset_is_the_next_utc_midnight(timestamp: u64) {
    let before = visitor_day_bounds(86_399);
    let at = visitor_day_bounds(86_400);
    let overflow = visitor_day_bounds(u64::MAX);
    let result = visitor_day_bounds(timestamp);
    assert(before == (0, Some(86_400)) && at == (1, Some(172_800)) && overflow.1.is_none()); // checks visitor_day_bounds_rule as visitor_day_bounds with visitor_allowance::visitor_reset_is_the_next_utc_midnight in visitor_allowance::tests::utc_day_and_reset_follow_midnight
    assert(result.0 as int * 86_400 <= timestamp);
    if let Some(midnight) = result.1 {
        assert(timestamp < midnight && midnight % 86_400 == 0);
    }
}

}
