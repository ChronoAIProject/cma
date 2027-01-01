verus! {

pub open spec fn desired_release_rule<Defaults>(
    lane: WarmPoolLane, agent_image: String, machine_image: Option<String>,
    agent_defaults: &Defaults, machine_defaults: Option<&Defaults>,
    result: DesiredReleasePlan<'_, Defaults>,
) -> bool {
    let machine_missing = machine_image is None || machine_defaults is None;
    let image = if lane is Agent { agent_image } else { machine_image->0 };
    let configured = lane is Agent || !machine_missing;
    &&& ((result is Unconfigured) <==> !configured)
    &&& ((result is EmptyImage) <==> configured && image@.len() == 0)
    &&& ((result is Present) <==> configured && image@.len() > 0)
    &&& (result matches DesiredReleasePlan::Present { image: chosen, defaults }
        ==> chosen@ == image@ && defaults == if lane is Agent { agent_defaults } else { machine_defaults->0 })
}

pub open spec fn inventory_capacity_rule<Capacity>(
    selected: Option<Capacity>, default: Capacity, result: Capacity,
) -> bool {
    &&& (selected is None ==> result == default)
    &&& (selected matches Some(retained) ==> result == retained)
}

}
