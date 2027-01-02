use std::collections::BTreeMap;

use layer2_core::profiles::{ModelAccess, PermissionLevel, SandboxProfileSnapshot, ThinkingEffort};
use layer2_core::sandbox::{Agent, Sandbox, SandboxCredentialSource, Worktree};
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::{
    AdapterCapabilities, AgentSlot, RuntimeOptions, SandboxCapacity, SandboxSpec,
};

use crate::review_rules::{self, Capabilities, Capability, Effort, LaunchPermission};
use crate::rules::{retained_journal_policy, retained_pool_image};
use crate::runtime_environment::environment_fields;
use crate::runtime_mapping_rules::{self as mapping, CredentialSource, ImageSource};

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
// formal: core — Legacy Sandbox, adapter attachment, and BSON-free environment projections delegate image, endpoint, reaches, and journal selection to the proved rules. read_runtime_home preserves an invalid Home before journal selection. | runtime_mapping_rules::image_source
pub fn sandbox_spec(sandbox: &Sandbox, deployment_id: &str) -> layer3_adapter::Result<SandboxSpec> {
    let custom_image = sandbox
        .custom_runtime_image_for_binding()
        .map_err(|error| layer3_adapter::AdapterError::Rejected(error.to_string()))?;
    let (bound_reaches, machine_included, _) = review_rules::sandbox_spec_choices(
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
    let source = match &sandbox.credential.source {
        SandboxCredentialSource::Managed => CredentialSource::Managed,
        SandboxCredentialSource::ManagedConnection { .. } => CredentialSource::ManagedConnection,
        SandboxCredentialSource::Provided { .. } => CredentialSource::Provided,
        SandboxCredentialSource::Binding { tool_endpoint, .. } => {
            CredentialSource::Binding(tool_endpoint.as_deref())
        }
    };
    spec.tool_proxy_url = mapping::tool_endpoint(source).map(str::to_owned);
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
        let home =
            review_rules::read_runtime_home(spec.home_volume.as_ref().map(|home| home.identity()))?;
        if let Some(enabled) = retained_journal_policy(
            home.as_deref(),
            &evidence.observation.runtime.home_identity,
            evidence.observation.legacy_journal_recovery_enabled,
        ) {
            spec.retained_journal_recovery = Some(enabled);
        }
    }
    let home = sandbox.lifecycle.home.as_deref();
    let native_image = home
        .and_then(|home| home.native_pool.as_deref())
        .map(|pool| pool.request.pool.spec.image.uri.as_str());
    let pool_image = |image| {
        retained_pool_image(
            image,
            sandbox
                .retained_runtime_binding()
                .map(|binding| binding.runtime_version.as_str()),
        )
        .to_owned()
    };
    // The immutable pool or retained claim provides the fallback. Only a
    // pool-backed runtime can use an updated image from its retained binding.
    spec.runtime_image = match mapping::image_source(custom_image, native_image) {
        ImageSource::Custom(image) => Some(image.to_owned()),
        ImageSource::NativePool(image) => Some(pool_image(image)),
        ImageSource::RetainedClaim => home
            .and_then(|home| home.retained_native_claim())
            .map(|claim| pool_image(&claim.request.pool.spec.image.uri)),
    };
    Ok(spec)
}

// formal: no decision — Project the original profile and reaches into cma_sandbox_ops::runtime_environment::environment_fields and use the fixed SandboxSpec defaults. Case environment_uses_the_profile_credential_mode
pub fn environment_spec(
    id: &layer2_core::SandboxId,
    profile: &SandboxProfileSnapshot,
    reaches: &[layer2_core::ServiceId],
    deployment_id: &str,
) -> SandboxSpec {
    let content = &profile.content;
    let entries = content.environment_variables.iter().enumerate()
        .map(|(index, variable)| (variable.name.as_str(), (index, variable.value.as_str())))
        .collect();
    let fields = environment_fields(
        id.as_str(),
        content.cpu_millis,
        content.memory_mib,
        content.runtime_image.as_deref(),
        entries,
        reaches,
        match content.model_access {
            ModelAccess::ChronoaiManaged => mapping::ModelAccess::ChronoaiManaged,
            ModelAccess::OwnCredentials => mapping::ModelAccess::OwnCredentials,
        },
        deployment_id,
    );
    SandboxSpec {
        sandbox_id: fields.sandbox.to_owned(),
        capacity: SandboxCapacity {
            cpu_millis: fields.cpu_millis,
            memory_mib: fields.memory_mib,
        },
        runtime_image: fields.image.map(str::to_owned),
        environment: fields.entries.into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect::<BTreeMap<_, _>>(),
        reaches: fields.reaches.iter().map(ToString::to_string).collect(),
        own_credential: fields.own_credential,
        created_by: fields.created_by.map(str::to_owned),
        ..SandboxSpec::default()
    }
}
