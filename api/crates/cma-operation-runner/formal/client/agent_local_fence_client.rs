use cma_operation_runner::fenced_timeout::agent_local_fence_rules::agent_local_fence;
use vstd::prelude::*;

verus! {

fn local_fence_binds_generation_and_entries() {
    let stale_generation = agent_local_fence(Some((4, 9)), Some(3), 50, Some((3, 2)), None);
    let stale_fence = agent_local_fence(Some((4, 9)), None, 8, None, None);
    let equal = agent_local_fence(Some((4, 9)), Some(4), 9, Some((4, 9)), Some((5, 8)));
    let retained = agent_local_fence(Some((4, 9)), None, 9, Some((3, 9)), Some((5, 10)));
    let first = agent_local_fence(None, None, 0, None, Some((5, 0)));
    let newer = agent_local_fence(Some((4, 9)), Some(5), 1, None, Some((5, 1)));
    assert(stale_generation is None && stale_fence is None);
    assert(retained matches Some(plan) && plan.generation == 4 && plan.remove_active && !plan.remove_staged);
    assert(first matches Some(plan) && plan.generation == 0 && !plan.remove_active && plan.remove_staged);
    assert(newer matches Some(plan) && plan.generation == 5 && plan.fence == 1 && !plan.remove_active && plan.remove_staged);
    assert(equal matches Some(plan) && plan.generation == 4 && plan.fence == 9 && plan.remove_active && !plan.remove_staged); // checks agent_local_fence_result with agent_local_fence_client::local_fence_binds_generation_and_entries in agent_local_fence::binds_the_watermark_and_selects_each_entry_independently
}

}
