use crate::store::LifecycleBehavior;
use cma_sandbox_ops::lifecycle_creation_refusal_rules::{
    lifecycle_creation_refusal, LifecycleAdmissionFailure, LifecycleCreationRefusal,
};
use cma_sandbox_ops::lifecycle_profile_defaults_rules::{
    lifecycle_profile_model, lifecycle_profile_modes, LifecycleProfileModeError,
};
use cma_sandbox_ops::lifecycle_repository_location_rules::{
    lifecycle_repository_location, LifecycleRepository, LifecycleRepositoryLocation,
};
use cma_sandbox_ops::lifecycle_repository_source_rules::{
    lifecycle_checkout_ref, lifecycle_repository_source, RepositorySource,
};
use cma_sandbox_ops::lifecycle_request_text_rules::{lifecycle_request_message, lifecycle_request_name};
use cma_sandbox_ops::lifecycle_service_selection_rules::{
    lifecycle_services, lifecycle_text_id, LifecycleServiceError,
};
use cma_sandbox_ops::lifecycle_setup;
use cma_sandbox_ops::lifecycle_setup_rules::{
    admitted_first_message_purpose, MessagePurpose, SetupBehavior,
};
use cma_sandbox_ops::lifecycle_validation_rules::{
    lifecycle_context, lifecycle_identifier, lifecycle_initial_title, lifecycle_retained_context,
    lifecycle_service_limit, ContextDecision,
    LifecycleTitleMode,
};
use layer1_public::rest::{
    AgentLifecycleCreateRequest, AgentLifecyclePermissions, AgentLifecycleProfile,
    AgentLifecycleProvisioningError,
};
use layer2_core::profiles::{
    AgentProfileContent, SkillRef, SkillSource, WorkspaceLocation,
};
use layer2_core::sandbox::{
    AgentServiceError, FirstMessagePurpose, SandboxServiceError, WorkspaceServiceError,
};
use url::Url;

// formal: blocked — Keep the Layer 1 repository's original JSON encoding for the setup builder.
fn repository_json(request: &AgentLifecycleCreateRequest) -> Option<String> {
    // JSON quotation keeps user-supplied URL/ref data distinct from instructions.
    request
        .repository
        .as_ref()
        .map(|repository| serde_json::to_string(repository).expect("repository is serializable"))
}

// formal: core — Supply the Layer 1 fields to the Ops setup builder.
pub(super) fn setup_message(request: &AgentLifecycleCreateRequest) -> String {
    lifecycle_setup::setup_message_for(
        false,
        request.machine_included,
        repository_json(request).as_deref(),
    )
}

// formal: core — Supply the Layer 1 machine flag for the public repository builder.
pub(super) fn public_repository_setup_message(request: &AgentLifecycleCreateRequest) -> String {
    lifecycle_setup::setup_message_for(true, request.machine_included, None)
}

// formal: blocked — Project each original Store behavior to the matching Ops tag. | CMA LifecycleBehavior | cma_sandbox_ops::lifecycle_setup::admitted::admitted_first_message | lifecycle_setup::admitted_setup_preserves_source_bytes_and_lazy_fallback
fn setup_behavior(behavior: LifecycleBehavior) -> SetupBehavior {
    match behavior {
        LifecycleBehavior::Legacy => SetupBehavior::Legacy,
        LifecycleBehavior::PromptRepository => SetupBehavior::PromptRepository,
        LifecycleBehavior::ManagedRepository => SetupBehavior::ManagedRepository,
        LifecycleBehavior::RepositoryChoice => SetupBehavior::RepositoryChoice,
        LifecycleBehavior::PublicRepository => SetupBehavior::PublicRepository,
    }
}

#[cfg(test)]
pub(super) fn first_message(request: &AgentLifecycleCreateRequest) -> String {
    lifecycle_setup::first_message(repository_json(request).as_deref())
}

// formal: blocked — Borrow the exact stored behavior and optional messages and supply the lazy Layer 1 repository codec for the Ops source rule.
pub(super) fn admitted_first_message(input: &crate::store::LifecycleInput) -> Option<String> {
    lifecycle_setup::admitted::admitted_first_message(
        input.request.initial_message.as_deref(),
        input.setup_message.as_deref(),
        setup_behavior(input.behavior),
        || repository_json(&input.request),
    )
}

// formal: core — Convert the purpose selected by Ops to the original Sandbox record tag.
pub(super) fn first_message_purpose(request: &AgentLifecycleCreateRequest) -> FirstMessagePurpose {
    match admitted_first_message_purpose(request.initial_message.as_deref()) {
        MessagePurpose::Task => FirstMessagePurpose::Task,
        MessagePurpose::Setup => FirstMessagePurpose::Setup,
    }
}

// formal: core — Map each Layer 1 title tag and keep the title selected by Ops. | cma_sandbox_ops::lifecycle_validation_rules::lifecycle_initial_title
pub(super) fn initial_title(request: &AgentLifecycleCreateRequest) -> Option<String> {
    use layer1_public::rest::AgentLifecycleTitleMode;

    let mode = request.title_mode.as_ref().map(|mode| match mode {
        AgentLifecycleTitleMode::Automatic => LifecycleTitleMode::Automatic,
        AgentLifecycleTitleMode::Named => LifecycleTitleMode::Named,
    });
    lifecycle_initial_title(mode, &request.name).map(str::to_owned)
}

// formal: blocked — Parse the original URL and return the first validation refusal. | URL parsing and the Layer 1 template | cma_sandbox_ops::lifecycle_repository_source_rules::lifecycle_repository_source | agent_lifecycle::validation::request_tests::request_refuses_in_the_existing_order
pub(super) fn validate_request(
    request: &AgentLifecycleCreateRequest,
) -> Result<(), AgentLifecycleProvisioningError> {
    request.validate_template()?;
    if !lifecycle_request_name(&request.name) {
        return Err(AgentLifecycleProvisioningError::Invalid(
            "name must contain 1-80 non-control bytes".into(),
        ));
    }
    if !lifecycle_request_message(
        request.initial_message.as_deref(),
        layer2_core::sandbox::MAX_FIRST_MESSAGE_BYTES,
    ) {
        return Err(AgentLifecycleProvisioningError::Invalid(
            "initial_message must contain non-whitespace text and at most 262144 UTF-8 bytes"
                .into(),
        ));
    }
    match lifecycle_context(
        request.initial_message.is_some(),
        request.repository.is_some(),
        request.sandbox_id.is_some(),
        request.workspace_id.is_some(),
    ) {
        ContextDecision::RepositoryNeedsNew => return Err(AgentLifecycleProvisioningError::Invalid(
            "repository tasks require a new Sandbox; existing Workspace and Sandbox context cannot be replaced".into(),
        )),
        ContextDecision::ChooseOne => return Err(AgentLifecycleProvisioningError::Invalid(
            "choose either sandbox_id or workspace_id".into(),
        )),
        ContextDecision::Allowed => (),
    }
    if !lifecycle_retained_context(
        request.workspace_id.as_ref().map(|id| id.as_bytes()),
        request.sandbox_id.as_ref().map(|id| id.as_bytes()),
        request.image.is_some(),
    ) {
        return Err(AgentLifecycleProvisioningError::Invalid(
            "an existing Sandbox or Workspace requires a valid id and inherits its runtime image".into(),
        ));
    }
    if let Some(image) = &request.image {
        if !lifecycle_text_id(&image.id, false) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "image id is invalid".into(),
            ));
        }
    }
    if let Some(repository) = &request.repository {
        if repository
            .connection_id
            .as_ref()
            .is_some_and(|id| !lifecycle_identifier(id.as_bytes(), 128))
        {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "GitHub connection id is invalid".into(),
            ));
        }
        let parsed = Url::parse(&repository.url).map_err(|_| {
            AgentLifecycleProvisioningError::Invalid("repository URL is invalid".into())
        })?;
        let segments: Vec<_> = parsed.path().trim_matches('/').split('/').collect();
        let task = request.initial_message.is_some();
        if !lifecycle_repository_source(
            RepositorySource {
                scheme: parsed.scheme(),
                host: parsed.host_str(),
                username: parsed.username(),
                password: parsed.password().is_some(),
                port: parsed.port().is_some(),
                query: parsed.query().is_some(),
                fragment: parsed.fragment().is_some(),
                segments: &segments,
            },
            task,
        ) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "repository must be an HTTPS GitHub URL".into(),
            ));
        }
        if repository.reference.as_deref().is_some_and(|reference| {
            !lifecycle_checkout_ref(reference, task)
        }) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "repository ref is invalid".into(),
            ));
        }
    }
    Ok(())
}

pub(super) fn agent_content(
    profile: &AgentLifecycleProfile,
) -> Result<AgentProfileContent, AgentLifecycleProvisioningError> {
    agent_content_for(profile, LifecycleBehavior::PromptRepository)
}

pub(crate) fn agent_content_for(
    profile: &AgentLifecycleProfile,
    behavior: LifecycleBehavior,
) -> Result<AgentProfileContent, AgentLifecycleProvisioningError> {
    let behavior = setup_behavior(behavior);
    let (thinking_effort, permission_level) = lifecycle_profile_modes(
        behavior,
        profile.reasoning_effort.as_deref(),
        profile.permission_mode.as_deref(),
    )
    .map_err(|error| match error {
        LifecycleProfileModeError::Reasoning(other) => AgentLifecycleProvisioningError::Invalid(
            format!("unsupported reasoning_effort {other}"),
        ),
        LifecycleProfileModeError::Permission(other) => AgentLifecycleProvisioningError::Invalid(
            format!("unsupported permission_mode {other}"),
        ),
    })?;
    let skills = profile
        .skills
        .iter()
        .map(|skill| {
            if !lifecycle_text_id(&skill.id, false) {
                return Err(AgentLifecycleProvisioningError::Invalid(
                    "skill id is invalid".into(),
                ));
            }
            Ok(SkillRef {
                source: SkillSource::Ornn,
                id: layer2_core::SkillId::new(skill.id.clone()),
                version: skill.version.clone(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let value = AgentProfileContent {
        isolated_agent: false,
        model: lifecycle_profile_model(behavior, profile.model.as_deref()).map(str::to_owned),
        thinking_effort,
        permission_level,
        skills,
        system_prompt: profile.system_prompt.clone().unwrap_or_default(),
    };
    value
        .validate()
        .map_err(|error| AgentLifecycleProvisioningError::Invalid(error.to_string()))?;
    Ok(value)
}

pub(super) fn services(
    permissions: &AgentLifecyclePermissions,
) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
    services_for(permissions, LifecycleBehavior::PromptRepository)
}

pub(super) fn services_for(
    permissions: &AgentLifecyclePermissions,
    behavior: LifecycleBehavior,
) -> Result<Vec<layer2_core::ServiceId>, AgentLifecycleProvisioningError> {
    if !lifecycle_service_limit(permissions.services.len()) {
        return Err(AgentLifecycleProvisioningError::Invalid(
            "at most 64 services may be selected".into(),
        ));
    }
    let requested: Vec<&str> = permissions.services.iter().map(String::as_str).collect();
    let services = lifecycle_services(
        setup_behavior(behavior),
        crate::config::REQUIRED_BASELINE_SERVICES,
        &requested,
    )
    .map_err(|error| {
        let detail = match error {
            LifecycleServiceError::Limit => "at most 64 services may be selected",
            LifecycleServiceError::Invalid => "service id is invalid",
        };
        AgentLifecycleProvisioningError::Invalid(detail.into())
    })?;
    Ok(services.into_iter().map(layer2_core::ServiceId::new).collect())
}

// formal: blocked — Bind the proved location to the original Workspace record, retaining the provider's archive URL validation. | layer3_adapter::public_repository_archive_url | cma_sandbox_ops::lifecycle_repository_location_rules::lifecycle_repository_location | lifecycle_validation::repository_location_keeps_the_original_source_and_identity
pub(super) fn repository_location(
    request: &AgentLifecycleCreateRequest,
    behavior: LifecycleBehavior,
    operation_id: &str,
) -> Result<WorkspaceLocation, AgentLifecycleProvisioningError> {
    let repository = request
        .repository
        .as_ref()
        .map(|repository| LifecycleRepository {
            url: repository.url.as_str(),
            reference: repository.reference.as_deref(),
            connection: repository.connection_id.as_deref(),
            operation_present: repository.operation.is_some(),
        });
    let location = lifecycle_repository_location(
        setup_behavior(behavior),
        repository,
        request.initial_message.is_some(),
        operation_id,
    );
    match location {
        LifecycleRepositoryLocation::Unavailable => {
            Err(AgentLifecycleProvisioningError::Unavailable)
        }
        LifecycleRepositoryLocation::PublicSnapshot {
            url,
            commit,
            operation_id,
        } => {
            layer3_adapter::public_repository_archive_url(url, commit)
                .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
            Ok(WorkspaceLocation::PublicRepositorySnapshot {
                url: url.into(),
                commit: commit.into(),
                operation_id: operation_id.into(),
            })
        }
        LifecycleRepositoryLocation::ConnectedSnapshot {
            url,
            reference,
            connection,
        } => Ok(WorkspaceLocation::RepositorySnapshot {
            url: url.into(),
            reference: reference.map(str::to_owned),
            connection_id: connection.map(str::to_owned),
        }),
        LifecycleRepositoryLocation::LegacyRepository { url, reference } => {
            Ok(WorkspaceLocation::GitRepository {
                url: url.into(),
                reference: reference.map(str::to_owned),
            })
        }
        LifecycleRepositoryLocation::Directory(name) => {
            Ok(WorkspaceLocation::Directory { name: name.into() })
        }
    }
}

// formal: blocked — Project the actual Sandbox error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_sandbox_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
pub(super) fn sandbox_error(error: SandboxServiceError) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_sandbox_refusal, LifecycleSandboxFailure};
    let failure = match error {
        SandboxServiceError::Forbidden => LifecycleSandboxFailure::Forbidden,
        SandboxServiceError::SandboxLimitReached { limit, live, usage } => LifecycleSandboxFailure::SandboxLimitReached { limit, live, usage },
        original @ SandboxServiceError::NameConflict => LifecycleSandboxFailure::NameConflict(original),
        original @ SandboxServiceError::SandboxOriginConflict => LifecycleSandboxFailure::SandboxOriginConflict(original),
        original @ SandboxServiceError::NotFound => LifecycleSandboxFailure::NotFound(original),
        original @ SandboxServiceError::ProfileNotFound => LifecycleSandboxFailure::ProfileNotFound(original),
        original @ SandboxServiceError::InvalidName => LifecycleSandboxFailure::InvalidName(original),
        original @ SandboxServiceError::InvalidOrigin => LifecycleSandboxFailure::InvalidOrigin(original),
        original @ SandboxServiceError::TrustConfirmationRequired { .. } => LifecycleSandboxFailure::TrustConfirmationRequired(original),
        original @ SandboxServiceError::InvalidServiceAccess => LifecycleSandboxFailure::InvalidServiceAccess(original),
        SandboxServiceError::AccountDeletionInProgress => LifecycleSandboxFailure::AccountDeletionInProgress,
        SandboxServiceError::CredentialSetupRequired => LifecycleSandboxFailure::CredentialSetupRequired,
        SandboxServiceError::ConnectionsRequired { .. } => LifecycleSandboxFailure::ConnectionsRequired,
        SandboxServiceError::AlwaysOnApprovalRequired => LifecycleSandboxFailure::AlwaysOnApprovalRequired,
        SandboxServiceError::GlobalCapacityReached => LifecycleSandboxFailure::GlobalCapacityReached,
        SandboxServiceError::Budget(_) => LifecycleSandboxFailure::Budget,
        SandboxServiceError::AdmissionPaused => LifecycleSandboxFailure::AdmissionPaused,
        SandboxServiceError::InvalidState => LifecycleSandboxFailure::InvalidState,
        SandboxServiceError::RetirementCleanupInProgress => LifecycleSandboxFailure::RetirementCleanupInProgress,
        SandboxServiceError::ServiceAccessRequiresPause => LifecycleSandboxFailure::ServiceAccessRequiresPause,
        SandboxServiceError::Corrupt(_) => LifecycleSandboxFailure::Corrupt,
        SandboxServiceError::Unavailable(_) => LifecycleSandboxFailure::Unavailable,
    };
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleSandboxRefusal;
    match lifecycle_sandbox_refusal(failure) {
        LifecycleSandboxRefusal::Resource(refusal) => resource_refusal(refusal),
        LifecycleSandboxRefusal::Limit { limit, live, usage } =>
            AgentLifecycleProvisioningError::SandboxLimitReached { limit, live, quota_usage: Some(usage) },
    }
}

// formal: blocked — Project the actual Workspace error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_workspace_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
pub(super) fn workspace_error(error: WorkspaceServiceError) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_workspace_refusal, LifecycleWorkspaceFailure};
    let failure = match error {
        WorkspaceServiceError::Forbidden => LifecycleWorkspaceFailure::Forbidden,
        WorkspaceServiceError::NotFound => LifecycleWorkspaceFailure::NotFound,
        original @ WorkspaceServiceError::SandboxNotReady => LifecycleWorkspaceFailure::SandboxNotReady(original),
        original @ WorkspaceServiceError::NameConflict => LifecycleWorkspaceFailure::NameConflict(original),
        original @ WorkspaceServiceError::LimitReached { .. } => LifecycleWorkspaceFailure::LimitReached(original),
        original @ WorkspaceServiceError::OriginConflict => LifecycleWorkspaceFailure::OriginConflict(original),
        original @ WorkspaceServiceError::ProfileNotFound => LifecycleWorkspaceFailure::ProfileNotFound(original),
        original @ WorkspaceServiceError::InvalidProfile(_) => LifecycleWorkspaceFailure::InvalidProfile(original),
        original @ WorkspaceServiceError::InvalidOrigin => LifecycleWorkspaceFailure::InvalidOrigin(original),
        WorkspaceServiceError::Connection(_) => LifecycleWorkspaceFailure::Connection,
        WorkspaceServiceError::RemovalSandboxPaused => LifecycleWorkspaceFailure::RemovalSandboxPaused,
        WorkspaceServiceError::HasLiveAgents => LifecycleWorkspaceFailure::HasLiveAgents,
        WorkspaceServiceError::TrustConfirmationRequired { .. } => LifecycleWorkspaceFailure::TrustConfirmationRequired,
        WorkspaceServiceError::RecoveryConflict => LifecycleWorkspaceFailure::RecoveryConflict,
        WorkspaceServiceError::Budget(_) => LifecycleWorkspaceFailure::Budget,
        WorkspaceServiceError::AdmissionPaused => LifecycleWorkspaceFailure::AdmissionPaused,
        WorkspaceServiceError::Corrupt(_) => LifecycleWorkspaceFailure::Corrupt,
        WorkspaceServiceError::Unavailable(_) => LifecycleWorkspaceFailure::Unavailable,
    };
    resource_refusal(lifecycle_workspace_refusal(failure))
}

// formal: blocked — Project the Domain prerequisite and serialize the selected services at the original request target. | Layer 1 JSON target and Sandbox Domain error | cma_sandbox_ops::lifecycle_connection_refusal_rules::lifecycle_connection_refusal | agent_lifecycle::validation::request_tests::connection_refusal_uses_the_original_target_and_each_service
pub(super) fn connection_error(
    error: layer2_core::sandbox::SandboxCredentialPrerequisiteError,
    target: serde_json::Value,
) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_connection_refusal_rules::{
        lifecycle_connection_refusal, LifecycleConnectionFailure, LifecycleConnectionRefusal,
    };
    use layer2_core::sandbox::SandboxCredentialPrerequisiteError;
    let failure = match error {
        SandboxCredentialPrerequisiteError::ConnectionsRequired { services } =>
            LifecycleConnectionFailure::ConnectionsRequired(services),
        SandboxCredentialPrerequisiteError::SetupRequired =>
            LifecycleConnectionFailure::SetupRequired,
        SandboxCredentialPrerequisiteError::Unavailable(detail) =>
            LifecycleConnectionFailure::Unavailable(detail),
    };
    match lifecycle_connection_refusal(failure) {
        LifecycleConnectionRefusal::Services(services) =>
            AgentLifecycleProvisioningError::ConnectionRequired {
                services: services.into_iter().map(|service| service.to_string()).collect(),
                connection_target: target,
            },
        LifecycleConnectionRefusal::Setup(service) =>
            AgentLifecycleProvisioningError::ConnectionRequired {
                services: vec![service.into()],
                connection_target: target,
            },
        LifecycleConnectionRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}

// formal: blocked — Project the actual Agent error tag and preserve its original public detail. | Layer 2 errors and Display | cma_sandbox_ops::lifecycle_resource_refusal_rules::lifecycle_agent_refusal | lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
pub(super) fn agent_error(error: AgentServiceError) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::{lifecycle_agent_refusal, LifecycleAgentFailure};
    let failure = match error {
        AgentServiceError::Forbidden => LifecycleAgentFailure::Forbidden,
        AgentServiceError::InvalidRequest(detail) => LifecycleAgentFailure::InvalidRequest(detail),
        original @ AgentServiceError::CreationConflict => LifecycleAgentFailure::CreationConflict(original),
        original @ AgentServiceError::StatusConflict { .. } => LifecycleAgentFailure::StatusConflict(original),
        original @ AgentServiceError::WorkConflict { .. } => LifecycleAgentFailure::WorkConflict(original),
        original @ AgentServiceError::StopReasonConflict => LifecycleAgentFailure::StopReasonConflict(original),
        original @ AgentServiceError::ControlConflict => LifecycleAgentFailure::ControlConflict(original),
        AgentServiceError::Connection(_) => LifecycleAgentFailure::Connection,
        AgentServiceError::ProfileNotFound => LifecycleAgentFailure::ProfileNotFound,
        AgentServiceError::WorkspaceNotFound => LifecycleAgentFailure::WorkspaceNotFound,
        AgentServiceError::NotFound => LifecycleAgentFailure::NotFound,
        AgentServiceError::WorkspaceNotReady => LifecycleAgentFailure::WorkspaceNotReady,
        AgentServiceError::SandboxNotReady => LifecycleAgentFailure::SandboxNotReady,
        AgentServiceError::CapabilityUnsupported { .. } => LifecycleAgentFailure::CapabilityUnsupported,
        AgentServiceError::RestartRuntimeUnsupported => LifecycleAgentFailure::RestartRuntimeUnsupported,
        AgentServiceError::RestartTurnUnsettled => LifecycleAgentFailure::RestartTurnUnsettled,
        AgentServiceError::LimitReached { .. } => LifecycleAgentFailure::LimitReached,
        AgentServiceError::WorktreeRecoveryConflict => LifecycleAgentFailure::WorktreeRecoveryConflict,
        AgentServiceError::LogCapacityExceeded => LifecycleAgentFailure::LogCapacityExceeded,
        AgentServiceError::Budget(_) => LifecycleAgentFailure::Budget,
        AgentServiceError::AdmissionPaused => LifecycleAgentFailure::AdmissionPaused,
        AgentServiceError::ModelFundingUnsupported => LifecycleAgentFailure::ModelFundingUnsupported,
        AgentServiceError::Corrupt(_) => LifecycleAgentFailure::Corrupt,
        AgentServiceError::Unavailable(_) => LifecycleAgentFailure::Unavailable,
    };
    resource_refusal(lifecycle_agent_refusal(failure))
}

// formal: no decision — Render each selected response and retain its original public payload.
fn resource_refusal(
    refusal: cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleResourceRefusal<impl std::fmt::Display>,
) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_resource_refusal_rules::LifecycleResourceRefusal;
    match refusal {
        LifecycleResourceRefusal::Forbidden => AgentLifecycleProvisioningError::Forbidden,
        LifecycleResourceRefusal::Conflict(error) => AgentLifecycleProvisioningError::Conflict(error.to_string()),
        LifecycleResourceRefusal::Invalid(error) => AgentLifecycleProvisioningError::Invalid(error.to_string()),
        LifecycleResourceRefusal::InvalidDetail(detail) => AgentLifecycleProvisioningError::Invalid(detail),
        LifecycleResourceRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}

// formal: core — Project the original CMA tag or Store error and render the proved refusal. | cma_sandbox_ops::lifecycle_creation_refusal_rules::lifecycle_creation_refusal
pub(super) fn creation_error(
    error: crate::store::LifecycleCreateError,
) -> AgentLifecycleProvisioningError {
    use crate::store::LifecycleCreateError;
    let failure = match &error {
        LifecycleCreateError::AdmissionPaused => LifecycleAdmissionFailure::AdmissionPaused,
        LifecycleCreateError::HomeCapacity => LifecycleAdmissionFailure::HomeCapacity,
        LifecycleCreateError::StaleReleasedRuntime => LifecycleAdmissionFailure::StaleReleasedRuntime,
        LifecycleCreateError::Store(error) => LifecycleAdmissionFailure::Store(error),
    };
    creation_refusal(lifecycle_creation_refusal(failure))
}

// formal: core — Apply the same lifecycle refusal to a standalone Store error. | cma_sandbox_ops::lifecycle_creation_refusal_rules::lifecycle_creation_refusal
pub(super) fn operation_error(error: layer2_core::StoreError) -> AgentLifecycleProvisioningError {
    creation_refusal(lifecycle_creation_refusal(LifecycleAdmissionFailure::Store(&error)))
}

// formal: no decision — Render each proved lifecycle refusal as its original public response.
fn creation_refusal(refusal: LifecycleCreationRefusal) -> AgentLifecycleProvisioningError {
    match refusal {
        LifecycleCreationRefusal::AdmissionPaused => AgentLifecycleProvisioningError::AdmissionPaused,
        LifecycleCreationRefusal::HomeCapacity => AgentLifecycleProvisioningError::HomeCapacity,
        LifecycleCreationRefusal::Conflict(detail) => AgentLifecycleProvisioningError::Conflict(detail.into()),
        LifecycleCreationRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}

// formal: blocked — Project the exact profile error before rendering the original detail. | Layer 2 profile errors and Display | cma_sandbox_ops::lifecycle_profile_refusal_rules::lifecycle_profile_refusal | lifecycle_validation::profile_refusal_keeps_only_the_existing_details
pub(super) fn profile_error(
    error: layer2_core::profiles::ProfileCreationError,
) -> AgentLifecycleProvisioningError {
    use cma_sandbox_ops::lifecycle_profile_refusal_rules::{
        lifecycle_profile_refusal, LifecycleProfileFailure, LifecycleProfileRefusal,
        LifecycleProfileStoreFailure,
    };
    use layer2_core::profiles::{store::ProfileStoreError, ProfileCreationError};
    let failure = match &error {
        ProfileCreationError::Forbidden => LifecycleProfileFailure::Forbidden,
        ProfileCreationError::Conflict => LifecycleProfileFailure::Conflict(&error),
        ProfileCreationError::Invalid(_) => LifecycleProfileFailure::Invalid(&error),
        ProfileCreationError::Store(store) => {
            let kind = match store {
                ProfileStoreError::NotFound => LifecycleProfileStoreFailure::NotFound,
                ProfileStoreError::Duplicate => LifecycleProfileStoreFailure::Duplicate,
                ProfileStoreError::Conflict => LifecycleProfileStoreFailure::Conflict,
                ProfileStoreError::ReferenceUnavailable => LifecycleProfileStoreFailure::ReferenceUnavailable,
                ProfileStoreError::Protected => LifecycleProfileStoreFailure::Protected,
                ProfileStoreError::Unavailable(_) => LifecycleProfileStoreFailure::Unavailable,
                ProfileStoreError::Corrupt(_) => LifecycleProfileStoreFailure::Corrupt,
                ProfileStoreError::Validation(_) => LifecycleProfileStoreFailure::Validation,
            };
            LifecycleProfileFailure::Store(kind, &error)
        }
    };
    match lifecycle_profile_refusal(failure) {
        LifecycleProfileRefusal::Forbidden => AgentLifecycleProvisioningError::Forbidden,
        LifecycleProfileRefusal::Conflict(error) => AgentLifecycleProvisioningError::Conflict(error.to_string()),
        LifecycleProfileRefusal::Invalid(error) => AgentLifecycleProvisioningError::Invalid(error.to_string()),
        LifecycleProfileRefusal::Unavailable => AgentLifecycleProvisioningError::Unavailable,
    }
}

#[cfg(test)]
#[path = "agent_lifecycle_validation_request_tests.rs"]
mod request_tests;
