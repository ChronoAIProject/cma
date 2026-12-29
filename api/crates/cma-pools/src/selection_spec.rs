verus! {

pub open spec fn cache_priority(ready: bool, generation: u64) -> int {
    (if ready { 18446744073709551616int } else { 0 }) + generation
}

pub open spec fn prefer_cache_rank(ready: bool, generation: u64, current: Option<(bool, u64)>) -> bool {
    match current {
        None => true,
        Some((has_ready, revision)) => cache_priority(ready, generation) > cache_priority(has_ready, revision),
    }
}

pub open spec fn cache_selection(ready: bool, generation: u64, current: Option<(bool, u64)>, selected: bool) -> bool {
    selected == prefer_cache_rank(ready, generation, current)
}

pub open spec fn effective_replica_count(default: u32, operator: Option<u32>, result: u32) -> bool {
    let wanted = operator.unwrap_or(default);
    result <= wanted && result <= 1000 && (result == wanted || result == 1000)
}

pub open spec fn selected_pool_matches(lane: WarmPoolLane, id: &str, active_image: Option<&str>,
    target: &WarmPoolTarget, image: &str, shape: &SelectedPoolShape, r: bool) -> bool {
    r == {
        &&& id@ == target.pool_id@ && id@ == shape.id@
        &&& (lane is Machine) == target.lane_machine
        &&& target.mode is LaneDefault
        &&& !(target.status is Draining || target.status is Removing || target.status is Retired)
        &&& active_image.is_some() && (active_image->Some_0)@ == image@ && shape.image@ == image@
        &&& shape.cpu_millis > 0 && shape.memory_mib > 0
    }
}

}
