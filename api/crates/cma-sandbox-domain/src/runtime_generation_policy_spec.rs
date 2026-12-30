verus! {

pub open spec fn runtime_generation_plan_rule(
    existing: Option<u64>, pinned: Option<u64>, high_water: u64, minimum: u64, result: RuntimeGenerationPlan,
) -> bool {
    match (existing, pinned) {
        (Some(held), _) => result == RuntimeGenerationPlan::Replay(held),
        (None, Some(target)) =>
            (target < minimum ==> result is Refuse)
            && (minimum <= target ==> result == RuntimeGenerationPlan::Reserve(target)),
        (None, None) => match result {
            RuntimeGenerationPlan::Refuse => high_water == u64::MAX,
            RuntimeGenerationPlan::Reserve(next) => high_water < next && minimum <= next
                && (next == minimum || next as int == high_water as int + 1),
            RuntimeGenerationPlan::Replay(_) => false,
        },
    }
}

}
