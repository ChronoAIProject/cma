verus! {

pub open spec fn creation_category_rule(origin: AgentCreationOrigin, category: AgentCreationCategory) -> bool {
    match origin {
        AgentCreationOrigin::Manual => category is Manual,
        AgentCreationOrigin::Trigger { .. } => category is Trigger,
        AgentCreationOrigin::ChannelBridge { .. } => category is ChannelBridge,
        AgentCreationOrigin::LegacyUnknown => category is LegacyUnknown,
    }
}

} // verus!
