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

pub open spec fn previous_pool_action(previous: Option<(&str, u32)>, id: &str, r: PreviousPoolAction) -> bool {
    let same = previous.is_some() && previous->Some_0.0@ == id@;
    let disable = previous.is_some() && !same && previous->Some_0.1 > 0;
    &&& (r is Reuse) == same
    &&& (r matches PreviousPoolAction::Disable { replicas } && replicas == 0) == disable
    &&& (r is Keep) == (!same && !disable)
}

pub open spec fn operator_selection(lane: &LaneRelease, id: &str, image: &str, replicas: u32,
    r: Result<OperatorSelection, WarmPoolModelError>) -> bool {
    let latest = if let Some(candidate) = lane.candidate {
        if candidate.release_seq > lane.release_seq { candidate.release_seq } else { lane.release_seq }
    } else { lane.release_seq };
    match r {
        Err(error) => latest >= i64::MAX && error == WarmPoolModelError::SignedRangeOverflow("release_seq"),
        Ok(plan) => {
            &&& latest < i64::MAX && plan.release_seq == latest + 1
            &&& (plan.pool_id@, plan.image@, plan.replicas) == (id@, image@, replicas)
            &&& match (plan.drain_candidate, lane.candidate) {
                (Some(pool), Some(candidate)) => pool@ == candidate.pool_id@ && pool@ != id@,
                (None, Some(candidate)) => candidate.pool_id@ == id@,
                (None, None) => true,
                _ => false,
            }
        },
    }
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
