verus! {

pub open spec fn promotion_request(candidate: &str, owner: &str, cooldown: i64, result: bool) -> bool {
    result == (candidate@.len() > 0 && owner@.len() > 0 && cooldown >= 0)
}

pub open spec fn promotion_activation(lane: WarmPoolLane, target: &WarmPoolTarget,
    target_image: &str, active_image: &str, result: Result<Option<WarmPoolStatus>, ActivationRefusal>) -> bool {
    let candidate = target.mode is LaneDefault && target.lane_machine == (lane is Machine)
        && target_image@ == active_image@;
    if !candidate {
        result == Err(ActivationRefusal::WrongTarget)
    } else {
        match target.status {
            WarmPoolStatus::Active => result == Ok(None),
            WarmPoolStatus::Preparing => result == Ok(Some(WarmPoolStatus::Preparing)),
            WarmPoolStatus::Retired => result == Err(ActivationRefusal::Transition(
                WarmPoolTransitionError::TerminalTombstoneImmutable)),
            status => result == Err(ActivationRefusal::Transition(
                WarmPoolTransitionError::InvalidEdge { from: status, to: WarmPoolStatus::Active })),
        }
    }
}

pub open spec fn promotion_predecessor(previous: Option<&str>, candidate: &str, result: Option<&str>) -> bool {
    &&& (result is Some) == (previous matches Some(id) && id@ != candidate@)
    &&& match result {
        Some(id) => previous matches Some(original) && original@ == id@,
        None => true,
    }
}

pub open spec fn promotion_drain_status(id: &str, observed: &WarmPoolTarget, result: Option<WarmPoolStatus>) -> bool {
    let matching = observed.pool_id@ == id@;
    &&& (result == Some(WarmPoolStatus::Preparing)) == (matching && observed.status is Preparing)
    &&& (result == Some(WarmPoolStatus::Active)) == (matching && observed.status is Active)
    &&& (result is None) == (!matching || !(observed.status is Preparing || observed.status is Active))
}

pub open spec fn promotion_drain_deadline<Guard>(id: &str, guard: Guard, now: i64,
    cooldown: i64, result: Result<PromotionDrain<Guard>, CooldownOverflow>) -> bool {
    let deadline = now as int + cooldown as int;
    if i64::MIN as int <= deadline <= i64::MAX as int {
        result matches Ok(plan) && plan.pool_id@ == id@ && plan.guard == guard
            && plan.eligible_after_ms as int == deadline
    } else {
        result is Err
    }
}

pub open spec fn promotion_write_order<Guard>(activation: Option<WarmPoolStatus>, drain: Option<PromotionDrain<Guard>>,
    writes: [Option<PromotionWrite<Guard>>; 3]) -> bool {
    let ordered = writes@;
    &&& ordered[0] == Some(PromotionWrite::PublishLane)
    &&& (ordered[1] is None) == (activation is None)
    &&& match activation {
        Some(status) => ordered[1] matches Some(PromotionWrite::Activate { from, to })
            && from == status && to is Active,
        None => true,
    }
    &&& (ordered[2] is None) == (drain is None)
    &&& match drain {
        Some(previous) => ordered[2] matches Some(PromotionWrite::Drain { pool, to, target_replicas, revision_delta })
            && pool == previous && to is Draining && target_replicas == 0 && revision_delta == 1,
        None => true,
    }
}

}
