//! Select the next action for a Preparing warm pool.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepare_reconcile_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PreparingMode {
    LaneDefault,
    OperatorCustom,
    OnDemandCold,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparingTarget<'a> {
    pub id: &'a str,
    pub machine: bool,
    pub mode: PreparingMode,
    pub desired_replicas: u32,
    pub operator_replicas: Option<u32>,
    pub bound: bool,
    pub leased: bool,
    pub reconcile_requested: bool,
    pub last_fence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PreparingObservation {
    pub observed: bool,
    pub deleting: bool,
    pub matches_binding: bool,
    pub desired_replicas: u32,
    pub ready_replicas: u32,
    pub fence: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparingLane<'a> {
    pub machine: bool,
    pub candidate_id: Option<&'a str>,
    pub active_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparingAction {
    Steady,
    ConvergeCandidate,
    ConvergeCold,
    Activate(Option<bool>),
    ConfirmBoundZero,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_needs_convergence_rule(bound, leased, requested, observed, target, result)))]
pub fn pool_needs_convergence(
    bound: bool,
    leased: bool,
    requested: bool,
    observed: Option<u32>,
    target: u32,
) -> bool {
    !bound || leased || requested || !matches!(observed, Some(replicas) if replicas == target)
}

/// Plan one step from the durable target, watch sample and ordered lane records.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures preparing_action_rule(target, observation, lanes, confirmed_zero, result),
))]
pub fn prepare_reconcile(
    target: &PreparingTarget<'_>,
    observation: Option<PreparingObservation>,
    lanes: &[PreparingLane<'_>],
    confirmed_zero: Option<bool>,
) -> PreparingAction {
    use PreparingAction::*;

    // A settled binding may be waiting for its first matching watch sample.
    if observation.is_none() && target.bound && !target.reconcile_requested && !target.leased {
        return Steady;
    }
    let desired = match observation {
        Some(observed) => Some(observed.desired_replicas),
        None => None,
    };
    if pool_needs_convergence(
        target.bound,
        target.leased,
        target.reconcile_requested,
        desired,
        target.desired_replicas,
    ) {
        return if matches!(target.mode, PreparingMode::OnDemandCold) {
            ConvergeCold
        } else {
            ConvergeCandidate
        };
    }
    let Some(observed) = observation else {
        return Steady;
    };
    if !observed.observed || observed.deleting {
        return Steady;
    }
    if !matches!(target.mode, PreparingMode::LaneDefault) {
        return Activate(None);
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= lanes.len(),
            forall |i: int| 0 <= i < index ==> !(#[trigger] preparing_lane_matches(lanes, target, i)),
        decreases lanes.len() - index,
    ))]
    while index < lanes.len() && lanes[index].machine != target.machine {
        index += 1;
    }
    if index == lanes.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(!(exists |i: int| #[trigger] preparing_first_lane(lanes, target, i)));
        }
        return Steady;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(preparing_first_lane(lanes, target, index as int));
        let first = choose |i: int| #[trigger] preparing_first_lane(lanes, target, i);
        assert(first == index as int) by {
            if first < index {
                assert(!preparing_lane_matches(lanes, target, first));
            }
            if first > index {
                assert(!preparing_lane_matches(lanes, target, index as int));
            }
        }
    }
    let lane = &lanes[index];
    if matches!(lane.candidate_id, Some(id) if id == target.id) {
        return Steady;
    }
    if matches!(lane.active_id, Some(id) if id == target.id) {
        return Activate(Some(true));
    }
    if target.operator_replicas != Some(0)
        || target.desired_replicas != 0
        || observed.ready_replicas != 0
        || !observed.matches_binding
    {
        return Steady;
    }
    match observed.fence {
        Some(fence) if fence == target.last_fence => Activate(Some(false)),
        Some(fence) if fence > target.last_fence => Steady,
        // An unchanged resize can retain an older watch fence. Read the live pair.
        _ => match confirmed_zero {
            None => ConfirmBoundZero,
            Some(true) => Activate(Some(false)),
            Some(false) => Steady,
        },
    }
}
