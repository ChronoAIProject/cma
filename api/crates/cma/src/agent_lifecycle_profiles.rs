//! Immutable inline profiles use the capacity captured at operation admission.
use super::*;
use cma_sandbox_ops::agent_lifecycle_profiles::display_name;
use layer2_core::profiles::EnvironmentVariable;

#[cfg(test)]
pub(crate) fn prepared_default_agent_profile(
) -> Result<layer2_core::profiles::AgentProfileContent, String> {
    prepared_default_agent_profile_for(&crate::config::FeatureFlags::default())
}

pub(crate) fn prepared_default_agent_profile_for(
    flags: &crate::config::FeatureFlags,
) -> Result<layer2_core::profiles::AgentProfileContent, String> {
    validation::agent_content(&guidance::profile_with_instructions(
        layer1_public::rest::AgentLifecycleProfile::default(),
        Some(guidance::prepared_admission_instructions(flags)),
    ))
    .map_err(|error| format!("default Agent preparation profile is invalid: {error:?}"))
}

pub(crate) fn inline_profile_key(key: &str, kind: &str) -> String {
    match crate::store::canary_key::operation_id(key) {
        Some(operation_id) => crate::store::canary_key::profile_key(operation_id, kind),
        None => format!("agent-manager:{key}:{kind}"),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn create_profiles(
    profiles: &PrivateProfileCreationService,
    caller: &Caller,
    request: &AgentLifecycleCreateRequest,
    runtime_image: Option<String>,
    key: &str,
    capacity: layer3_adapter::SandboxCapacity,
    limits: layer2_core::sandbox::SandboxLimits,
    behavior: LifecycleBehavior,
    availability: layer2_core::profiles::SandboxProfileAvailability,
    operation_id: &str,
) -> Result<
    (AgentProfileRevision, WorkspaceProfileRef, SandboxProfileRef),
    AgentLifecycleProvisioningError,
> {
    let profile = request.profile.clone().unwrap_or_default();
    let agent = validation::agent_content_for(&profile, behavior)?;
    let canary_operation = crate::store::canary_key::operation_id(key);
    let profile_key = |kind| inline_profile_key(key, kind);
    // The Workspace has no Agent references; only Sandbox publication depends
    // on its revision. Finish both idempotent branches before returning, keeping
    // Agent-first error precedence and leaving partial private profiles replayable.
    let (agent_result, dependent_result) = tokio::join!(
        async {
            profiles
                .create_agent_for_owner(
                    &caller.subject,
                    &profile_key("agent"),
                    display_name(&request.name, ""),
                    "Inline Agent Manager configuration".into(),
                    agent,
                )
                .await
                .map_err(validation::profile_error)
        },
        async {
            let workspace_content = WorkspaceProfileContent {
                location: repository_location(request, behavior, operation_id)?,
                name: if behavior == LifecycleBehavior::Legacy && request.repository.is_some() {
                    String::new()
                } else {
                    "workspace".into()
                },
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            };
            let workspace_revision = profiles
                .create_workspace_for_owner(
                    &caller.subject,
                    &profile_key("workspace"),
                    display_name(&request.name, " workspace"),
                    "Inline Agent Manager workspace".into(),
                    workspace_content,
                )
                .await
                .map_err(validation::profile_error)?;
            let workspace_ref = WorkspaceProfileRef {
                id: WorkspaceProfileId(workspace_revision.profile_id.to_string()),
                revision: workspace_revision.revision,
            };

            // Plain default-Agent Sandboxes (including repository preflight
            // paths) follow the managed Agent lane rather than pinning an
            // explicit image onto the Sandbox profile.
            let drop_default_agent_pin = canary_operation.is_none()
                && request.image.is_none()
                && !request.desktop
                && !request.machine_included;
            let desired_runtime_image = if drop_default_agent_pin {
                None
            } else {
                runtime_image.clone()
            };
            let sandbox_content = inline_sandbox_content(
                request,
                desired_runtime_image,
                capacity,
                limits,
                behavior,
                Some(workspace_ref.clone()),
            )?;
            let sandbox_key = profile_key("sandbox");
            let sandbox_name = display_name(&request.name, " sandbox");
            let sandbox_input = |content| layer2_core::profiles::PrivateSandboxProfileInput {
                name: sandbox_name.clone(),
                description: "Inline Agent Manager sandbox configuration".into(),
                content,
                availability,
            };
            let sandbox_revision = match profiles
                .create_sandbox_configured_for_owner(
                    &caller.subject,
                    &sandbox_key,
                    sandbox_input(sandbox_content),
                )
                .await
            {
                Err(layer2_core::profiles::ProfileCreationError::Conflict)
                    if drop_default_agent_pin && runtime_image.is_some() =>
                {
                    // In-flight operations created before this change already
                    // materialized their private profile with the admitted Agent
                    // image pinned; replay that exact immutable profile.
                    let legacy_content = inline_sandbox_content(
                        request,
                        runtime_image,
                        capacity,
                        limits,
                        behavior,
                        Some(workspace_ref.clone()),
                    )?;
                    profiles
                        .create_sandbox_configured_for_owner(
                            &caller.subject,
                            &sandbox_key,
                            sandbox_input(legacy_content),
                        )
                        .await
                        .map_err(validation::profile_error)?
                }
                result => result.map_err(validation::profile_error)?,
            };
            let sandbox_ref = SandboxProfileRef {
                id: SandboxProfileId(sandbox_revision.profile_id.to_string()),
                revision: sandbox_revision.revision,
            };
            Ok::<_, AgentLifecycleProvisioningError>((workspace_ref, sandbox_ref))
        },
    );
    let agent_revision = agent_result?;
    let (workspace_ref, sandbox_ref) = dependent_result?;
    Ok((agent_revision, workspace_ref, sandbox_ref))
}

pub(crate) fn canary_sandbox_content(
    input: &LifecycleInput,
    workspace: WorkspaceProfileRef,
) -> Result<SandboxProfileContent, AgentLifecycleProvisioningError> {
    let capacity = input
        .capacity
        .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
    let request =
        guidance::provisioning_request(&input.request, input.managed_agent_instructions.as_deref());
    inline_sandbox_content(
        &request,
        input.resolved_image.clone(),
        capacity,
        input.captured_limits(),
        input.behavior,
        Some(workspace),
    )
}

// formal: no decision — Pass the profile permissions through services_for and forward the validated list for repository access.
pub(crate) fn inline_service_scopes(
    request: &AgentLifecycleCreateRequest,
    behavior: LifecycleBehavior,
) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
    let defaults = layer1_public::rest::AgentLifecyclePermissions::default();
    let permissions = inline_permissions(request, &defaults)?;
    let validated = validation::services_for(permissions, behavior)?;
    repository_services(request, behavior, validated)
}

// formal: blocked — Select the supplied or default permissions for validation. | cross-crate call | cma-auth proves consent_targets::inline_scope. CMA passes whether the request has a profile. | composition::personal_services::tests::quota_matches_the_inline_default_and_preflight_preserves_the_selected_connection
fn inline_permissions<'a>(
    request: &'a AgentLifecycleCreateRequest,
    defaults: &'a layer1_public::rest::AgentLifecyclePermissions,
) -> Result<&'a layer1_public::rest::AgentLifecyclePermissions, AgentLifecycleProvisioningError> {
    use cma_auth::consent_targets::{inline_scope, InlineStep, ScopeChange};
    let source = inline_scope(InlineStep::Permissions {
        provided: request.profile.is_some(),
    });
    match (source, request.profile.as_ref()) {
        (ScopeChange::Default, None) => Ok(defaults),
        (ScopeChange::Provided, Some(profile)) => Ok(&profile.permissions),
        _ => Err(AgentLifecycleProvisioningError::Unavailable),
    }
}

// formal: blocked — Add GitHub once to validated services for nonpublic repository work. | cross-crate call | cma-auth proves consent_targets::inline_scope. CMA passes the validated list, repository mode, message and operation facts. | composition::personal_services::tests::quota_matches_the_inline_default_and_preflight_preserves_the_selected_connection
fn repository_services(
    request: &AgentLifecycleCreateRequest,
    behavior: LifecycleBehavior,
    mut permissions: Vec<layer2_core::ServiceId>,
) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
    use cma_auth::consent_targets::{inline_scope, InlineStep, ScopeChange};
    let services: Vec<_> = permissions.iter().map(|id| id.as_str()).collect();
    let change = inline_scope(InlineStep::Validated {
        services: &services,
        public: behavior == LifecycleBehavior::PublicRepository,
        repository: request.repository.is_some(),
        message: request.initial_message.is_some(),
        operation: request
            .repository
            .as_ref()
            .and_then(|repo| repo.operation)
            .is_some(),
    });
    match change {
        ScopeChange::Append => permissions.push(layer2_core::ServiceId::new("api-github")),
        ScopeChange::Keep => {}
        _ => return Err(AgentLifecycleProvisioningError::Unavailable),
    }
    Ok(permissions)
}

pub(super) fn inline_sandbox_content(
    request: &AgentLifecycleCreateRequest,
    runtime_image: Option<String>,
    capacity: layer3_adapter::SandboxCapacity,
    limits: layer2_core::sandbox::SandboxLimits,
    behavior: LifecycleBehavior,
    workspace: Option<WorkspaceProfileRef>,
) -> Result<SandboxProfileContent, AgentLifecycleProvisioningError> {
    Ok(SandboxProfileContent {
        runtime_image,
        cpu_millis: capacity.cpu_millis,
        memory_mib: capacity.memory_mib,
        service_scopes: inline_service_scopes(request, behavior)?,
        agent_provider: AgentProvider::Codex,
        model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: limits.max_workspaces,
        max_agents_per_workspace: limits.max_agents_per_workspace,
        workspace_profiles: workspace.into_iter().collect(),
        software_install_commands: Vec::new(),
        environment_variables: if request.machine_included {
            vec![EnvironmentVariable {
                name: "CMA_MACHINE_INCLUDED".into(),
                value: "1".into(),
            }]
        } else {
            Vec::new()
        },
    })
}

#[cfg(test)]
#[path = "agent_lifecycle_profiles_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_lifecycle_profile_name_tests.rs"]
mod name_tests;

#[cfg(test)]
#[path = "agent_lifecycle_profile_parallel_tests.rs"]
mod parallel_tests;

#[cfg(test)]
#[path = "agent_lifecycle_profile_origin_tests.rs"]
mod origin_tests;
