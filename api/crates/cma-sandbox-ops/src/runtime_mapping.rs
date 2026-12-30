use std::collections::BTreeMap;

use layer2_core::profiles::{ModelAccess, PermissionLevel, SandboxProfileSnapshot, ThinkingEffort};
use layer2_core::sandbox::{Agent, Sandbox, Worktree};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{
    AdapterCapabilities, AgentSlot, RuntimeOptions, SandboxCapacity, SandboxSpec,
};

use crate::review_rules::{self, Capabilities, Capability, Effort, LaunchPermission};
use crate::rules::{retained_journal_policy, retained_pool_image};

// formal: blocked — Legacy aggregate projections delegate to profile_runtime_options for the slot, model and credential mapping | public_profile_runtime_mapping_preserves_agent_options
pub fn runtime_options(agent: &Agent, sandbox: &Sandbox, worktree: &Worktree) -> RuntimeOptions {
    profile_runtime_options(
        &agent.profile.content,
        &sandbox.profile.content,
        &agent.id,
        &worktree.path,
    )
}

// formal: core — Legacy profile enum projections feed the exact launch effort and permission rule; formatting constructs the original runtime paths | review_rules::launch_options
pub fn profile_runtime_options(
    agent: &layer2_core::profiles::AgentProfileContent,
    sandbox: &layer2_core::profiles::SandboxProfileContent,
    agent_id: &layer2_core::AgentId,
    worktree_path: &str,
) -> RuntimeOptions {
    let effort = match agent.thinking_effort {
        ThinkingEffort::Minimal => Effort::Minimal,
        ThinkingEffort::Low => Effort::Low,
        ThinkingEffort::Medium => Effort::Medium,
        ThinkingEffort::High => Effort::High,
        ThinkingEffort::XHigh => Effort::XHigh,
    };
    let options = review_rules::launch_options(
        effort,
        agent.permission_level == PermissionLevel::Autonomous,
        sandbox.model_access == ModelAccess::OwnCredentials,
    );
    RuntimeOptions {
        isolated_agent: agent.isolated_agent,
        model: agent.model.clone(),
        reasoning_effort: match options.effort {
            Effort::Minimal => layer3_adapter::ReasoningEffort::Minimal,
            Effort::Low => layer3_adapter::ReasoningEffort::Low,
            Effort::Medium => layer3_adapter::ReasoningEffort::Medium,
            Effort::High => layer3_adapter::ReasoningEffort::High,
            Effort::XHigh => layer3_adapter::ReasoningEffort::XHigh,
        },
        permission: match options.permission {
            LaunchPermission::Guarded => layer3_adapter::PermissionLevel::Guarded,
            LaunchPermission::Autonomous => layer3_adapter::PermissionLevel::Autonomous,
        },
        own_credential: options.own_credential,
        working_directory: worktree_path.into(),
        home_directory: format!("/home/cma/.cma/agents/{agent_id}/home"),
        slot: AgentSlot::new(agent_id.to_string()),
    }
}

// formal: core — Legacy adapter booleans project into the exact advertised ability selection, then collect the corresponding capability tags | review_rules::capability_selection
pub fn runtime_capabilities(capabilities: AdapterCapabilities) -> RuntimeCapabilities {
    let Capabilities {
        conversation,
        snapshot,
        steer,
        interrupt,
        usage,
        resources,
    } = review_rules::capability_selection((
        capabilities.conversation,
        capabilities.snapshot,
        capabilities.steer,
        capabilities.interrupt,
        capabilities.usage,
        capabilities.resources,
    ));
    RuntimeCapabilities::new(
        [conversation, snapshot, steer, interrupt, usage, resources]
            .into_iter()
            .flatten()
            .map(|capability| match capability {
                Capability::Conversation => RuntimeCapability::Conversation,
                Capability::Snapshot => RuntimeCapability::Snapshot,
                Capability::Steer => RuntimeCapability::Steer,
                Capability::Interrupt => RuntimeCapability::Interrupt,
                Capability::Usage => RuntimeCapability::Usage,
                Capability::Resources => RuntimeCapability::Resources,
            }),
    )
}

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter error and caller contract"
)]
// formal: blocked — Legacy credential, pool request, home attachment and profile projection and BTreeMap effects; retained image and journal policy selection use the proved rules | retained_pool_image_rule
pub fn sandbox_spec(sandbox: &Sandbox, deployment_id: &str) -> layer3_adapter::Result<SandboxSpec> {
    let custom_image = sandbox
        .custom_runtime_image_for_binding()
        .map_err(|error| layer3_adapter::AdapterError::Rejected(error.to_string()))?;
    let (bound_reaches, machine_included, pool_image) = review_rules::sandbox_spec_choices(
        sandbox.runtime.is_some(),
        sandbox.trigger_machine_image().is_some(),
        custom_image.is_some(),
    );
    let reaches = if bound_reaches {
        sandbox
            .credential
            .runtime_reaches(sandbox.runtime.as_ref().expect("bound runtime selected"))
    } else {
        sandbox.credential.effective_reaches()
    };
    let mut spec = environment_spec(&sandbox.id, &sandbox.profile, &reaches, deployment_id);
    if let layer2_core::sandbox::SandboxCredentialSource::Binding { tool_endpoint, .. } =
        &sandbox.credential.source
    {
        spec.tool_proxy_url = tool_endpoint.clone();
    }
    // The saved profile remains immutable. A queued migration retains the old
    // image; only its validated successor binding can select the admitted target.
    spec.runtime_image = custom_image.map(str::to_owned);
    if machine_included {
        spec.environment
            .insert("CMA_MACHINE_INCLUDED".into(), "1".into());
    }
    spec.home_volume = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .map(Box::new);
    if let Some(evidence) = &sandbox.lifecycle.retained_startup_policy {
        let home = spec
            .home_volume
            .as_ref()
            .and_then(|home| home.identity().ok());
        if let Some(enabled) = retained_journal_policy(
            home.as_deref(),
            &evidence.observation.runtime.home_identity,
            evidence.observation.legacy_journal_recovery_enabled,
        ) {
            spec.retained_journal_recovery = Some(enabled);
        }
    }
    if pool_image {
        spec.runtime_image = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| {
                home.native_pool
                    .as_ref()
                    .map(|pool| &pool.request)
                    .or_else(|| home.retained_native_claim().map(|claim| &claim.request))
            })
            .map(|request| {
                // Original pool authority stays immutable; the current binding
                // records the actual image after an admitted software update.
                retained_pool_image(
                    &request.pool.spec.image.uri,
                    sandbox
                        .retained_runtime_binding()
                        .map(|binding| binding.runtime_version.as_str()),
                )
                .to_owned()
            });
    }
    Ok(spec)
}

// formal: blocked — Legacy profile and credential projection, BTreeMap and adapter path strings | fresh_open_rule
pub fn environment_spec(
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
