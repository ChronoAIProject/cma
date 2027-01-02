verus! {

pub open spec fn lane_generation_rule(
    current: Option<(&WarmPoolTarget, &str)>, lane: &LaneRelease, image: &str, generation: u64,
    result: LaneGenerationStep,
) -> bool {
    let serves = current matches Some((target, stored_image))
        && target.mode is LaneDefault && target.lane_machine == (lane.lane is Machine)
        && stored_image@ == image@;
    let live = current matches Some((target, _)) && (target.status is Preparing || target.status is Active);
    let aborted = current matches Some((target, _))
        && (target.status is Draining || target.status is Removing)
        && target.release_seq > lane.release_seq;
    let use_current = current is None || (serves && live);
    let wait = serves && aborted;
    &&& ((result is UseCurrent) <==> use_current)
    &&& ((result is WaitingForRetirement) <==> wait)
    &&& ((result is TryNext) <==> !use_current && !wait && generation < 1_023)
    &&& ((result is Exhausted) <==> !use_current && !wait && generation >= 1_023)
}

pub open spec fn lane_candidate_readiness_rule(
    observation: Option<PoolObservation>, target_replicas: u32, result: (u32, bool),
) -> bool {
    &&& (observation is None ==> result.0 == 0)
    &&& (observation matches Some(observed) ==> result.0 == observed.ready_replicas)
    &&& (result.1 <==> (observation matches Some(observed)
        && observed.observed && !observed.deleting && observed.ready_replicas >= target_replicas))
}

pub open spec fn expired_lane_release_rule(
    expired: Option<(u64, &str)>, release_seq: u64, image: &str, suppressed: bool,
) -> bool {
    suppressed <==> (expired matches Some((seq, prior)) && release_seq == seq && prior@ == image@)
}

pub open spec fn lane_default_retarget_rule(
    target: &WarmPoolTarget, replicas: u32, retarget: bool,
) -> bool {
    retarget <==> (target.status is Active && replicas != target.target_replicas)
}

pub open spec fn lane_step_label_rule(step: &LaneStep, label: &str) -> bool {
    &&& ((step is Current) <==> label@ == "current"@)
    &&& ((step is Unconfigured) <==> label@ == "unconfigured"@)
    &&& ((step is Staged) <==> label@ == "staged"@)
    &&& ((step is Waiting) <==> label@ == "waiting"@)
    &&& ((step is Promoted) <==> label@ == "promoted"@)
    &&& ((step is Aborted) <==> label@ == "aborted"@)
    &&& ((step is Retargeted) <==> label@ == "retargeted"@)
    &&& ((step is Retiring) <==> label@ == "retiring"@)
    &&& ((step is Lost) <==> label@ == "lost"@)
}

pub open spec fn lane_candidate_deadline_rule<E>(
    retained: Option<i64>, step: &Result<LaneStep, E>, now_ms: i64, result: Option<i64>,
) -> bool {
    let cleared = step matches Ok(outcome) && (outcome is Promoted || outcome is Aborted);
    let staged = step matches Ok(outcome) && outcome is Staged;
    let new_deadline = now_ms as int + CANDIDATE_PREWARM_DEADLINE_MS as int;
    &&& (cleared ==> result.is_none())
    &&& (staged ==> result == Some(if new_deadline > i64::MAX { i64::MAX } else { new_deadline as i64 }))
    &&& (!cleared && !staged ==> result == retained)
}

pub open spec fn lane_sleep_rule(now_ms: i64, deadline_ms: Option<i64>, result: u64) -> bool {
    let gap = deadline_ms.unwrap() as int - now_ms as int;
    &&& 50 <= result <= 30_000
    &&& (deadline_ms.is_none() ==> result == 30_000)
    &&& (deadline_ms.is_some() && gap < 50 ==> result == 50)
    &&& (deadline_ms.is_some() && gap > 30_000 ==> result == 30_000)
    &&& (deadline_ms.is_some() && 50 <= gap <= 30_000
        ==> result == gap)
}

}
