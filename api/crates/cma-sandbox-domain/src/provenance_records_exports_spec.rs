pub use comparison::{
    same_creation_origin, same_optional_actor, same_provisioning_origin,
};

verus! {
pub open spec fn creation_category_rule(origin: &AgentCreationOrigin, result: AgentCreationCategory) -> bool {
    result == match origin {
        AgentCreationOrigin::Manual => AgentCreationCategory::Manual,
        AgentCreationOrigin::Trigger { .. } => AgentCreationCategory::Trigger,
        AgentCreationOrigin::ChannelBridge { .. } => AgentCreationCategory::ChannelBridge,
        AgentCreationOrigin::LegacyUnknown => AgentCreationCategory::LegacyUnknown,
    }
}
}
