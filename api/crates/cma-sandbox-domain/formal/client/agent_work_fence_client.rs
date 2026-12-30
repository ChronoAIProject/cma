use cma_sandbox_domain::agent_work::{hydrated_operation_fence, work_control_fence};
use vstd::prelude::*;

verus! {

pub fn check_hydrated_fence(recorded: u64, observed: u64) {
    let retained = hydrated_operation_fence(u64::MAX, 1);
    let advanced = hydrated_operation_fence(1, 2);
    let equal = hydrated_operation_fence(7, 7);
    assert(retained == u64::MAX && advanced == 2 && equal == 7); // checks hydrated_fence_rule with agent_work_fence_client::check_hydrated_fence in agent_work_fences::stored_operation_fence_is_monotone
    let result = hydrated_operation_fence(recorded, observed);
    assert(result >= recorded && result >= observed);
    assert(result == recorded || result == observed);
}

pub fn check_work_control_fence(operation: u64, next_work: u64, successor: u64) {
    let advanced = work_control_fence(3, 1, 2);
    let zero = work_control_fence(3, 0, 2);
    let limit = work_control_fence(i64::MAX as u64 - 1, 1, 2);
    assert(advanced == Some(4u64) && zero is None && limit is None); // checks work_control_fence_rule with agent_work_fence_client::check_work_control_fence in agent_work_fences::control_fence_preserves_all_three_lower_bounds
    let result = work_control_fence(operation, next_work, successor);
    assert(result is Some ==> result->0 > operation && result->0 >= next_work && result->0 >= successor);
    assert(result is Some ==> next_work > 0 && result->0 < i64::MAX as u64);
}

}
