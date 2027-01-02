use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn writable_shape_row_rule(
    lane: WarmPoolLane,
    row_lane: WarmPoolLane,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    replicas: u32,
    pool_id: &str,
    selected: Option<&str>,
    result: WritableShapeRow,
) -> bool {
    let active = status is Active;
    let in_lane = (lane is Agent && row_lane is Agent) || (lane is Machine && row_lane is Machine);
    let live = active || status is Preparing;
    let default = in_lane && live && mode is LaneDefault && replicas > 0
        && (selected matches Some(id) && id@ == pool_id@);
    let cold = in_lane && live && mode is OnDemandCold;
    let transitioning = in_lane && mode is OnDemandCold && (status is Draining || status is Removing);
    &&& result is SelectedDefault <==> default
    &&& result is Cold <==> cold
    &&& result is Transitioning <==> transitioning
    &&& result is Ignore <==> !default && !cold && !transitioning
    &&& (result matches WritableShapeRow::SelectedDefault { active: observed } ==> observed == active)
    &&& (result matches WritableShapeRow::Cold { active: observed } ==> observed == active)
}


pub open spec fn occupied_pool_generation_rule(
    occupied: Option<u64>, generation: u64, result: u64,
) -> bool {
    &&& result >= generation && result >= occupied.unwrap_or(0)
    &&& (result == generation || occupied == Some(result))
}

pub open spec fn cold_pool_numeric_rank(active: bool, generation: u64) -> int {
    generation as int + if active { u64::MAX as int + 1 } else { 0int }
}

pub open spec fn prefer_cold_pool_rule(
    candidate: (bool, u64, &str), previous: Option<(bool, u64, &str)>, result: bool,
) -> bool {
    result == match previous {
        None => true,
        Some(old) => {
            let current_rank = cold_pool_numeric_rank(old.0, old.1);
            let proposed_rank = cold_pool_numeric_rank(candidate.0, candidate.1);
            proposed_rank > current_rank || (proposed_rank == current_rank
                && crate::text_order::text_before(old.2.spec_bytes(), candidate.2.spec_bytes()))
        },
    }
}

pub open spec fn finish_writable_pool_rule(
    cold: Option<(bool, u64, String)>, transitioning: bool, occupied: Option<u64>,
    result: WritablePoolShape,
) -> bool {
    &&& (result is Live) <==> (cold is Some)
    &&& result matches WritablePoolShape::Live { pool_id, active }
        ==> active == cold->Some_0.0 && pool_id@ == cold->Some_0.2@
    &&& (result is Transitioning) <==> (cold is None && transitioning)
    &&& result matches WritablePoolShape::Absent { next_generation } ==> match occupied {
        None => next_generation == 0,
        Some(last) => (last < u64::MAX && next_generation as int == last as int + 1)
            || (last == u64::MAX && next_generation == last),
    }
}

}
