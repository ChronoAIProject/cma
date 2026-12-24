//! Definitions that move to `cma-pools`.

use super::*;

pub(in super::super) fn profile_runtime_options(
    agent: &layer2_core::profiles::AgentProfileContent,
    sandbox: &layer2_core::profiles::SandboxProfileContent,
    agent_id: &layer2_core::AgentId,
    worktree_path: &str,
) -> RuntimeOptions {
    RuntimeOptions {
        isolated_agent: agent.isolated_agent,
        model: agent.model.clone(),
        reasoning_effort: match agent.thinking_effort {
            ThinkingEffort::Minimal => layer3_adapter::ReasoningEffort::Minimal,
            ThinkingEffort::Low => layer3_adapter::ReasoningEffort::Low,
            ThinkingEffort::Medium => layer3_adapter::ReasoningEffort::Medium,
            ThinkingEffort::High => layer3_adapter::ReasoningEffort::High,
            ThinkingEffort::XHigh => layer3_adapter::ReasoningEffort::XHigh,
        },
        permission: match agent.permission_level {
            PermissionLevel::Guarded => layer3_adapter::PermissionLevel::Guarded,
            PermissionLevel::Autonomous => layer3_adapter::PermissionLevel::Autonomous,
        },
        own_credential: sandbox.model_access == ModelAccess::OwnCredentials,
        working_directory: worktree_path.into(),
        home_directory: format!("/home/cma/.cma/agents/{agent_id}/home"),
        slot: AgentSlot::new(agent_id.to_string()),
    }
}

pub(crate) fn runtime_capabilities(capabilities: AdapterCapabilities) -> RuntimeCapabilities {
    let values = [
        (capabilities.conversation, RuntimeCapability::Conversation),
        (capabilities.snapshot, RuntimeCapability::Snapshot),
        (capabilities.steer, RuntimeCapability::Steer),
        (capabilities.interrupt, RuntimeCapability::Interrupt),
        (capabilities.usage, RuntimeCapability::Usage),
        (capabilities.resources, RuntimeCapability::Resources),
    ];
    RuntimeCapabilities::new(
        values
            .into_iter()
            .filter_map(|(enabled, capability)| enabled.then_some(capability)),
    )
}

pub(in super::super) fn environment_spec(
    id: &layer2_core::SandboxId,
    profile: &SandboxProfileSnapshot,
    reaches: &[layer2_core::ServiceId],
    deployment_id: &str,
) -> SandboxSpec {
    SandboxSpec {
        sandbox_id: id.to_string(),
        capacity: SandboxCapacity {
            cpu_millis: profile.content.cpu_millis,
            memory_mib: profile.content.memory_mib,
        },
        runtime_image: profile.content.runtime_image.clone(),
        environment: profile
            .content
            .environment_variables
            .iter()
            .map(|variable| (variable.name.clone(), variable.value.clone()))
            .collect::<BTreeMap<_, _>>(),
        reaches: reaches.iter().map(ToString::to_string).collect(),
        own_credential: profile.content.model_access == ModelAccess::OwnCredentials,
        created_by: Some(deployment_id.into()),
        ..SandboxSpec::default()
    }
}
