verus! {

pub open spec fn lane_retarget_update_rule(
    pool_id: &str,
    replicas: u32,
    now_ms: i64,
    observation: LaneRetargetObservation<'_>,
    updated: Option<LaneRetargetUpdate<'_>>,
) -> bool {
    let eligible = observation matches LaneRetargetObservation::Selected { active_pool_id: Some(active), operator }
        && active@ == pool_id@
        && (operator matches Some(chosen) ==> chosen == replicas);
    &&& ((updated is Some) <==> eligible)
    &&& (updated matches Some(write) ==> write.pool_id == pool_id
        && write.replicas == replicas && write.now_ms == now_ms)
}

}
