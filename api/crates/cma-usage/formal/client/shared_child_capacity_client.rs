use cma_usage::shared_child_capacity_rules::*;
use vstd::prelude::*;

verus! {

fn check_child_capacity_read() {
    let at_limit = child_capacity_read(16);
    let above_limit = child_capacity_read(17);
    assert(at_limit is LegacyReservation); // checks child_capacity_read_rule as child_capacity_read with check_child_capacity_read in shared_child_capacity::only_over_limit_skips_the_legacy_read
    assert(above_limit == ChildCapacityRead::Count(17));
}

fn check_child_capacity_retained() {
    let absent = child_capacity_retained(16, false);
    let present = child_capacity_retained(16, true);
    assert(present == Err(())); // checks child_capacity_retained_rule as child_capacity_retained with check_child_capacity_retained in shared_child_capacity::a_retained_reservation_refuses_the_count
    assert(absent == Ok(16));
}

}
