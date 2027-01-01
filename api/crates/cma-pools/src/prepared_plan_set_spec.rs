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

}
