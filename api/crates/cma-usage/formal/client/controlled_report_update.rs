use cma_usage::controlled_report_update::{controlled_report_update, ControlledWrite};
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
}
