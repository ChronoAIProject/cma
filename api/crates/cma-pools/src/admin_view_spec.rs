verus! {

pub open spec fn admin_lane_matches(lanes: &[LaneRelease], pool_id: Seq<char>, i: int) -> bool {
    &&& 0 <= i < lanes@.len()
    &&& (lanes@[i].active_default_pool_id matches Some(active) && active@ == pool_id)
}

pub open spec fn admin_serves_lane_rule(lanes: &[LaneRelease], pool_id: &str, result: bool) -> bool {
    result <==> exists |i: int| #[trigger] admin_lane_matches(lanes, pool_id@, i)
}

pub open spec fn admin_view_rule(
    target: &WarmPoolTarget, bound: bool, requested: bool, watch: Option<AdminWatch>,
    failure: Option<&str>, lanes: &[LaneRelease], view: AdminView,
) -> bool {
    let applied = target.op_lease.is_none() && !requested && bound;
    let observed = watch matches Some(sample) &&
        sample.observed && sample.desired == target.target_replicas;
    let ready = if observed { Some(watch.unwrap().ready) } else { None };
    let demand = target.target_replicas;
    let disabled = target.status is Retired || (failure.is_none() &&
        ((target.status is Preparing || target.status is Active) && demand == 0
            || !(target.status is Preparing) && applied && observed && demand == 0 && ready == Some(0)));
    let unavailable = !(target.status is Retired) && failure.is_some();
    let available = !(target.status is Retired || target.status is Preparing)
        && failure.is_none() && applied && observed && demand > 0
        && (ready matches Some(count) && count >= demand);
    let drained = target.status is Retired ||
        (target.status is Draining && applied && demand == 0 && ready == Some(0));
    let retiring = !drained && (target.status is Draining || target.status is Removing);
    let degraded = target.status is Active && applied && demand > 0 && ready == Some(0);
    &&& view.observed == observed
    &&& view.provider_target == (if watch.is_some() { Some(watch.unwrap().desired) } else { None })
    &&& view.ready == ready
    &&& (view.status@ == "disabled"@ <==> disabled)
    &&& (view.status@ == "unavailable"@ <==> unavailable)
    &&& (view.status@ == "ready"@ <==> available)
    &&& (view.status@ == "pending"@ <==> !(disabled || unavailable || available))
    &&& (drained <==> (view.retirement_status matches Some(label) && label@ == "drained"@))
    &&& (retiring <==> (view.retirement_status matches Some(label) && label@ == "pending"@))
    &&& (view.retirement_status.is_none() <==> !(drained || retiring))
    &&& (failure.is_some() ==> view.error == failure)
    &&& (failure.is_none() && degraded ==> (view.error matches Some(message)
        && message@ == "Native provider reports zero Ready members; the pool is degraded."@))
    &&& (failure.is_none() && !degraded ==> view.error.is_none())
    &&& (view.current_runtime <==> exists |i: int| #[trigger] admin_lane_matches(lanes, target.pool_id@, i))
}

}
