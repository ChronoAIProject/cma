use cma_usage::controlled_report_update::{controlled_report_update, next_rollup_batch, ControlledWrite};
use vstd::prelude::*;

verus! {

fn check_controlled_report_update(count: usize, key: &str, holder: &str, collection: &str) {
    let plan = controlled_report_update(count, key, holder, collection);
    assert((plan is Ok) == (count <= 200));
    if let Ok(steps) = plan {
        assert(steps@[0] matches ControlledWrite::Apply { collection: target } && target@ == collection@);
        assert(steps@[1] matches ControlledWrite::Fence { key: slot, holder: worker } && worker@ == holder@ && slot@ == key@); // checks controlled_report_update_rule as export_controlled_report_update with check_controlled_report_update in controlled_report_update::pins_batch_boundary_and_fence_order
    }
    let last = controlled_report_update(200, "rollup", "worker", "projection");
    assert(last is Ok);
    let denied = controlled_report_update(201, "rollup", "worker", "projection");
    assert(denied matches Err(error) && error is Busy);
}

fn check_rollup_batches() {
    let mut offset = 0;
    let first = next_rollup_batch(401, &mut offset);
    assert(first == Some((0usize, 200usize)) && offset == 200); // checks next_rollup_batch_rule as report_rollup_batch with check_rollup_batches in controlled_report_update::rollup_batch_boundaries
    let second = next_rollup_batch(401, &mut offset);
    assert(second == Some((200usize, 400usize)) && offset == 400);
    let last = next_rollup_batch(401, &mut offset);
    assert(last == Some((400usize, 401usize)) && offset == 401);
    let consumed = next_rollup_batch(401, &mut offset);
    assert(consumed.is_none() && offset == 401);
    let mut initial = 0;
    let empty = next_rollup_batch(0, &mut initial);
    assert(empty.is_none() && initial == 0);
    let previous: usize = usize::MAX - 1;
    let mut final_offset = previous;
    let saturated = next_rollup_batch(usize::MAX, &mut final_offset);
    assert(saturated == Some((previous, usize::MAX)) && final_offset == usize::MAX);
}
}
