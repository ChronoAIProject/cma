verus! {

pub open spec fn local_fence_removes(
    entry: Option<(u64, u64)>,
    generation: Option<u64>,
    fence: u64,
) -> bool {
    entry matches Some((entry_generation, entry_fence))
        && (generation is None || generation == Some(entry_generation))
        && entry_fence <= fence
}

pub open spec fn agent_local_fence_result(
    watermark: Option<(u64, u64)>,
    requested_generation: Option<u64>,
    fence: u64,
    active: Option<(u64, u64)>,
    staged: Option<(u64, u64)>,
    update: Option<LocalFenceUpdate>,
) -> bool {
    let retained = match watermark {
        Some(retained) => retained,
        None => (0u64, 0u64),
    };
    let generation = match requested_generation {
        Some(generation) => generation,
        None => retained.0,
    };
    let current = generation > retained.0 || (generation == retained.0 && fence >= retained.1);
    &&& (update is Some <==> current)
    &&& (update matches Some(plan) ==> {
        &&& plan.generation == generation && plan.fence == fence
        &&& plan.remove_active == local_fence_removes(active, requested_generation, fence)
        &&& plan.remove_staged == local_fence_removes(staged, requested_generation, fence)
    })
}

}
