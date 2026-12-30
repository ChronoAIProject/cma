verus! {

pub open spec fn channel_requested_capability_rule<P>(history: &Option<P>, result: ResourceCapability) -> bool {
    ((result is ManageBridge) && (*history is Some))
        || ((result is ViewDetails) && (*history is None))
}

pub open spec fn channel_read_plan_rule<P>(
    manage_bridge: bool, history: Option<P>, result: Result<ChannelReadPlan<P>, AccessError>,
) -> bool {
    match result {
        Ok(plan) => plan.history == history
            && (if manage_bridge {
                plan.capability is ManageBridge
            } else {
                (history is None) && (plan.capability is ViewDetails)
            }),
        Err(error) => (error is Forbidden) && !manage_bridge && (history is Some),
    }
}

pub open spec fn channel_read_disclosure_rule<B, H>(
    capability: ResourceCapability, bindings: B, history: Option<H>, result: (Option<B>, Option<H>),
) -> bool {
    result == if capability is ManageBridge { (Some(bindings), history) } else { (None, None) }
}

}
