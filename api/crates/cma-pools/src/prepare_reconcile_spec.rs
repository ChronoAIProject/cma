verus! {

pub open spec fn pool_needs_convergence_rule(
    bound: bool, leased: bool, requested: bool, observed: Option<u32>, target: u32, result: bool,
) -> bool {
    !result <==> bound && !leased && !requested && observed == Some(target)
}

pub open spec fn preparing_lane_matches(
    lanes: &[PreparingLane], target: &PreparingTarget, i: int,
) -> bool {
    0 <= i < lanes@.len() && lanes@[i].machine == target.machine
}

pub open spec fn preparing_first_lane(
    lanes: &[PreparingLane], target: &PreparingTarget, i: int,
) -> bool {
    &&& preparing_lane_matches(lanes, target, i)
    &&& forall |earlier: int| 0 <= earlier < i
        ==> !(#[trigger] preparing_lane_matches(lanes, target, earlier))
}

pub open spec fn preparing_action_rule(
    target: &PreparingTarget,
    observation: Option<PreparingObservation>,
    lanes: &[PreparingLane],
    confirmed_zero: Option<bool>,
    result: PreparingAction,
) -> bool {
    let settled = target.bound && !target.leased && !target.reconcile_requested;
    let sample_replicas = if let Some(sample) = observation { Some(sample.desired_replicas) } else { None };
    let converge = !settled || (observation.is_some() && sample_replicas != Some(target.desired_replicas));
    let stable_watch = !converge && observation.is_some()
        && observation.unwrap().observed && !observation.unwrap().deleting;
    let lane_default = target.mode is LaneDefault;
    let first = choose |i: int| #[trigger] preparing_first_lane(lanes, target, i);
    let lane_ready = stable_watch && lane_default
        && (exists |i: int| #[trigger] preparing_first_lane(lanes, target, i))
        && !(lanes@[first].candidate_id matches Some(candidate) && candidate@ == target.id@);
    let selected = lane_ready && (lanes@[first].active_id matches Some(active) && active@ == target.id@);
    let sample = observation.unwrap();
    let zero = lane_ready && !selected && target.operator_replicas == Some(0)
        && target.desired_replicas == 0 && sample.ready_replicas == 0 && sample.matches_binding;
    let still_owned = !(sample.fence matches Some(fence) && fence > target.last_fence);
    let verified_zero = zero && still_owned
        && (sample.fence == Some(target.last_fence) || confirmed_zero == Some(true));
    let check_zero = zero && still_owned && sample.fence != Some(target.last_fence) && confirmed_zero.is_none();
    let activate_direct = stable_watch && !lane_default;
    &&& (result is ConvergeCold <==> converge && target.mode is OnDemandCold)
    &&& (result is ConvergeCandidate <==> converge && !(target.mode is OnDemandCold))
    &&& (result == PreparingAction::Activate(None) <==> activate_direct)
    &&& (result == PreparingAction::Activate(Some(true)) <==> selected)
    &&& (result == PreparingAction::Activate(Some(false)) <==> verified_zero)
    &&& (result is ConfirmBoundZero <==> check_zero)
    &&& (result is Steady <==> !(converge || activate_direct || selected || verified_zero || check_zero))
}

}
