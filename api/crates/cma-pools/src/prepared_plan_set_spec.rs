verus! {

pub open spec fn prepared_lane_config_rule(
    count: u8, image: &str, lane: WarmPoolLane, result: Option<PreparedLaneConfig>,
) -> bool {
    &&& (result.is_none() <==> count == 0)
    &&& (result matches Some(config) ==> {
        &&& config.image@ == image@
        &&& (lane is Agent ==> config.runtime_image.is_none() && config.machine_environment.is_none())
        &&& (lane is Machine ==> (config.runtime_image == Some(image)
            && (config.machine_environment matches Some(env)
                && env.0@ == "CMA_MACHINE_INCLUDED"@ && env.1@ == "1"@)))
    })
}

pub open spec fn prepared_machine_config_rule(
    count: u8, image: Option<&str>, result: Result<Option<PreparedLaneConfig>, &str>,
) -> bool {
    &&& (result.is_err() <==> image.is_none() && count > 0)
    &&& (result matches Err(message) ==> message@ == "prepared Machine image missing"@)
    &&& (image.is_none() && count == 0 ==> result matches Ok(None))
    &&& (image matches Some(uri) ==> (result matches Ok(plan)
        && prepared_lane_config_rule(count, uri, WarmPoolLane::Machine, plan)))
}

pub open spec fn prepared_release_plan_rule<P>(
    plans: &PreparedPlans<P>, lane: WarmPoolLane, result: Option<&P>,
) -> bool {
    let configured = if lane is Agent { plans.agent } else { plans.machine };
    &&& (result.is_none() <==> configured.is_none())
    &&& (result matches Some(plan) ==> configured == Some(*plan))
}

pub open spec fn prepared_selected_capacity_rule<C>(
    selected: Option<(&str, C)>, requested: &str, result: Result<Option<C>, PreparedLaneReleaseChanged>,
) -> bool {
    &&& (selected is None ==> result == Ok(None))
    &&& (selected matches Some((image, capacity)) ==> {
        if image@ == requested@ {
            result == Ok(Some(capacity))
        } else {
            result == Err(PreparedLaneReleaseChanged)
        }
    })
}

pub open spec fn prepared_release_match_rule(
    lane: WarmPoolLane, agent: &str, machine: Option<&str>, requested: &str,
    result: Result<ReleasedLane, PreparedLaneReleaseChanged>,
) -> bool {
    let agent_match = lane is Agent && agent@ == requested@;
    let machine_match = lane is Machine && (machine matches Some(image) && image@ == requested@);
    &&& (agent_match ==> result == Ok(ReleasedLane::Agent))
    &&& (machine_match ==> result == Ok(ReleasedLane::Machine))
    &&& (!agent_match && !machine_match ==> result == Err(PreparedLaneReleaseChanged))
}

pub open spec fn prepared_lane_target_rule(
    target: i32, replicas: Option<u32>, has_plan: bool, result: Result<(), PreparedLaneTargetError>,
) -> bool {
    let enabled = replicas matches Some(count) && count > 0;
    &&& (target <= 0 || (enabled && has_plan) ==> result == Ok(()))
    &&& (target > 0 && !enabled ==> result == Err(PreparedLaneTargetError::Disabled))
    &&& (target > 0 && enabled && !has_plan ==> result == Err(PreparedLaneTargetError::MissingPlan))
}

}
