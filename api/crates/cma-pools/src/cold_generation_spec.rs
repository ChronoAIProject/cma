verus! {

pub open spec fn selectable_cold_generation(
    target: Option<&WarmPoolTarget>, lane: WarmPoolLane,
) -> bool {
    target is None || (target matches Some(row)
        && row.mode is OnDemandCold
        && row.lane_machine == (lane is Machine)
        && !(row.status is Retired))
}

pub open spec fn cold_generation_rule(
    target: Option<&WarmPoolTarget>, lane: WarmPoolLane, current: u64, observed_count: u64,
    result: ColdGenerationStep,
) -> bool {
    let selectable = selectable_cold_generation(target, lane);
    let next_exists = observed_count < 1_024 && current < u64::MAX;
    &&& ((result is UseCurrent) <==> selectable)
    &&& ((result is Advance) <==> !selectable && next_exists)
    &&& ((result is Exhausted) <==> !selectable && !next_exists)
    &&& (result matches ColdGenerationStep::Advance(next) ==> next as int == current as int + 1)
}

}
