verus! {

pub open spec fn lane_bootstrap_plan_rule(
    agent_image: Option<&str>,
    machine_image: Option<&str>,
    result: [(WarmPoolLane, Option<&str>); 2],
) -> bool {
    &&& result@[0].0 is Agent
    &&& result@[1].0 is Machine
    &&& crate::lane_default::first_image_rule(agent_image, result@[0].1)
    &&& crate::lane_default::first_image_rule(machine_image, result@[1].1)
}

}
