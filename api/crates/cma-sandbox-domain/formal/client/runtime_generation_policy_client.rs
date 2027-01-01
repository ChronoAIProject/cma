use cma_sandbox_domain::runtime_generation_policy::{plan_runtime_generation, RuntimeGenerationPlan};
use vstd::prelude::*;

verus! {

pub fn check_runtime_generation_plan(held: u64, pinned: Option<u64>, high_water: u64, minimum: u64) {
    let replayed = plan_runtime_generation(Some(held), pinned, high_water, minimum);
    assert(replayed == RuntimeGenerationPlan::Replay(held)); // checks runtime_generation_plan_rule with runtime_generation_policy_client::check_runtime_generation_plan in runtime_generation_policy::generation_custody_precedes_new_allocation
    let existing = plan_runtime_generation(Some(2), Some(8), u64::MAX, u64::MAX);
    let pinned = plan_runtime_generation(None, Some(8), u64::MAX, 5);
    let rejected = plan_runtime_generation(None, Some(8), 1, 9);
    let higher = plan_runtime_generation(None, None, 2, 10);
    let successor = plan_runtime_generation(None, None, 2, 1);
    let overflow = plan_runtime_generation(None, None, u64::MAX, 1);
    assert(existing == RuntimeGenerationPlan::Replay(2));
    assert(pinned == RuntimeGenerationPlan::Reserve(8));
    assert(rejected is Refuse);
    assert(higher == RuntimeGenerationPlan::Reserve(10));
    assert(successor == RuntimeGenerationPlan::Reserve(3));
    assert(overflow is Refuse);
}

}
