//! The user-facing Agent Manager lifecycle request.
//!
//! The compatibility Agent routes still expose the retained hierarchy, but the
//! lifecycle entry point deliberately accepts only an inline request.  A
//! trusted composition supplies the provisioning implementation through the
//! `AgentLifecycleProvisioner` port below.

use async_trait::async_trait;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use layer2_core::{resource_access::CallerContext, Caller};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use utoipa::ToSchema;

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleCreateRequest {
    /// 1 to 64 Unicode characters, with no leading or trailing whitespace and no control characters.
    #[schema(min_length = 1, max_length = 64)]
    pub name: String,
    /// Omission retains the named-title behavior of existing clients and requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_mode: Option<AgentLifecycleTitleMode>,
    /// Exact initial task, at most 262144 UTF-8 bytes and not whitespace-only.
    /// Replaces the readiness prompt after preparation; omission retains setup.
    /// Repository tasks prepare an immutable source checkout in a new Sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_message: Option<String>,
    /// Versioned recommended task inputs, verified before lifecycle admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<AgentLifecycleTaskTemplate>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub desktop: bool,
    /// Provision a desktop-capable Linux runtime for this Agent.
    ///
    /// Desktop runtimes are immutable Sandbox configuration.  The option is
    /// therefore supported only when this request creates a new Sandbox.
    /// Omit the option when adding an Agent to an existing Sandbox or Workspace;
    /// those requests retain the parent's immutable desktop configuration.
    #[serde(default)]
    pub machine_included: bool,
    /// Add an Agent to this owned, ready Workspace using its existing Sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Create an empty Workspace and Agent inside this owned Sandbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<AgentLifecycleImageReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<AgentLifecycleRepository>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<AgentLifecycleProfile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentLifecycleTitleMode {
    Automatic,
    Named,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleTaskTemplate {
    pub id: String,
    pub version: u32,
    /// Exact required field set for the selected template; unknown fields are refused.
    pub fields: std::collections::BTreeMap<String, String>,
}

impl AgentLifecycleCreateRequest {
    pub fn validate_template(&self) -> Result<(), AgentLifecycleProvisioningError> {
        use layer2_core::sandbox::task_template::{compile_task_template, TaskTemplateError};
        let Some(template) = &self.template else {
            return Ok(());
        };
        let compiled = compile_task_template(&template.id, template.version, &template.fields)
            .map_err(AgentLifecycleProvisioningError::Template)?;
        if self.initial_message.as_deref() != Some(compiled.as_str()) {
            return Err(AgentLifecycleProvisioningError::Template(
                TaskTemplateError::new("task_template_message_mismatch", Some("initial_message")),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleImageReference {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleRepository {
    pub url: String,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Credential scope required by the repository work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<GitHubRepositoryNeed>,
    /// Select one connection from the owner's GitHub inventory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubRepositoryNeed {
    PublicRepositoryWrite,
    PrivateRepositoryRead,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub skills: Vec<AgentLifecycleSkill>,
    #[serde(default)]
    pub permissions: AgentLifecyclePermissions,
}

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleSkill {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecyclePermissions {
    #[serde(default)]
    pub services: Vec<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentLifecycleCreateReceipt {
    pub id: String,
    pub status: String,
}

/// The authorized result read from the winning creation operation.
#[derive(Debug, Clone)]
pub enum AgentLifecycleCreateOutcome {
    InFlight(AgentLifecycleCreateReceipt),
    /// The immutable public response recorded at terminal publication.
    Terminal {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    IdempotencyPayloadMismatch,
    StaleFence,
}

/// The original caller input and any authority supplied by the creation proof.
pub struct AgentLifecycleCreateSubmission<'a> {
    pub request: AgentLifecycleCreateRequest,
    pub idempotency_key: &'a str,
    /// Raw HTTP body hash. The admission ledger hashes canonical caller input separately.
    pub wire_fingerprint: [u8; 32],
    pub proof: Option<super::creation_outcomes::Submission>,
}

/// A durable lifecycle event exposed to Agent Manager clients.  The event
/// stream is intentionally small and phase-oriented: the runtime owns the
/// detailed sandbox events, while CMA exposes observed provisioning stages.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentLifecycleEventView {
    pub sequence: u64,
    pub phase: String,
    pub status: String,
    pub message: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgentLifecycleConnectionRequired {
    pub services: Vec<String>,
    pub target: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_access: Option<RepositoryAccessRefusal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_scope_repair: Option<RepositoryScopeRepair>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RepositoryScopeRepair {
    pub connection_id: String,
    pub operation: GitHubRepositoryNeed,
    pub required_scope: String,
    pub manage_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepositoryAccessRefusal {
    VerificationUnavailable,
    InsufficientScope,
    MissingConnection,
    RepositoryUnavailable,
    ReferenceUnavailable,
    RuntimeUnsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum AgentLifecycleFailure {
    SandboxLimitReached {
        limit: u16,
        live: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(value_type = Option<Object>)]
        quota_usage: Option<layer2_core::sandbox::SandboxQuotaUsage>,
    },
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AgentLifecycleOperationView {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<String>,
    pub status: String,
    pub phase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Omitted without an Agent ID or when observation fails; null for a missing or Deleted Agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, nullable = true)]
    pub callback_url: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<AgentLifecycleFailure>,
    pub events: Vec<AgentLifecycleEventView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<AgentLifecycleConnectionRequired>,
}

#[derive(Debug, Error)]
pub enum AgentLifecycleOperationReadError {
    #[error("the Agent lifecycle operation does not exist")]
    NotFound,
    #[error("the authenticated caller cannot read this Agent lifecycle operation")]
    Forbidden,
    #[error("the Agent lifecycle operation store is unavailable")]
    Unavailable,
    #[error("{0}")]
    Conflict(String),
}

impl IntoResponse for AgentLifecycleOperationReadError {
    fn into_response(self) -> Response {
        let (status, slug, code) = match self {
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "agent-lifecycle-operation-not-found",
                "not_found",
            ),
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                "agent-lifecycle-operation-forbidden",
                "permission_denied",
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent-lifecycle-operation-unavailable",
                "temporarily_unavailable",
            ),
            Self::Conflict(_) => (
                StatusCode::CONFLICT,
                "agent-lifecycle-operation-conflict",
                "creation_cancellation_unavailable",
            ),
        };
        let body = super::problem_document(status, slug, &self.to_string(), code);
        super::problem_response(status, body)
    }
}

/// Owner-scoped operation status, phase events and cancellation before allocation.
#[async_trait]
pub trait AgentLifecycleOperationReader: Send + Sync {
    async fn cancel_unallocated(
        &self,
        _caller: &Caller,
        _operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError> {
        Err(AgentLifecycleOperationReadError::Unavailable)
    }
    async fn read(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleOperationReadError>;
}

#[derive(Debug, Error)]
pub enum AgentLifecycleProvisioningError {
    #[error("The selected task template has invalid inputs.")]
    Template(layer2_core::sandbox::task_template::TaskTemplateError),
    #[error("sandbox limit reached: {live} of {limit}")]
    SandboxLimitReached {
        limit: u16,
        live: u64,
        quota_usage: Option<layer2_core::sandbox::SandboxQuotaUsage>,
    },
    #[error("new work is temporarily paused; existing work continues")]
    AdmissionPaused,
    #[error("retained home capacity is temporarily unavailable")]
    HomeCapacity,
    #[error("{}", layer2_core::sandbox::INSUFFICIENT_CREDIT_DETAIL)]
    CreditRestricted,
    #[error("desktop is unavailable: {0}")]
    DesktopUnsupported(String),
    #[error("the Agent Manager lifecycle implementation is unavailable")]
    Unavailable,
    #[error("Setup timed out while waiting for the Sandbox and workspace. Check your existing Sandbox and Agent before starting another task. If setup is still incomplete, contact support with setup operation ID {operation_id}.")]
    ParentReadinessTimedOut { operation_id: String },
    #[error("the authenticated caller cannot create an Agent")]
    Forbidden,
    #[error("sign in again to authorize the selected Image Manager image")]
    SignInRequired,
    #[error("the selected Image Manager image is not accessible to this account")]
    ImageAccessDenied,
    #[error("new custom image selections are unavailable")]
    ImageSelectionUnsupported,
    #[error("invalid Agent lifecycle request: {0}")]
    Invalid(String),
    #[error("the selected services need to be connected before provisioning")]
    ConnectionRequired {
        services: Vec<String>,
        connection_target: Value,
    },
    #[error("GitHub repository access could not be verified")]
    RepositoryAccessRequired {
        connection_target: Value,
        reason: RepositoryAccessRefusal,
        repair: Option<Box<RepositoryScopeRepair>>,
    },
    #[error("Agent lifecycle request conflicts with existing state: {0}")]
    Conflict(String),
}

/// Provisioning port implemented by the composed Agent Manager.
#[async_trait]
pub trait AgentLifecycleProvisioner: Send + Sync {
    async fn submit_creation(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        input: AgentLifecycleCreateSubmission<'_>,
    ) -> Result<AgentLifecycleCreateOutcome, AgentLifecycleProvisioningError> {
        let AgentLifecycleCreateSubmission {
            request,
            idempotency_key,
            proof,
            ..
        } = input;
        let receipt = match proof {
            Some(submission) => {
                self.create_with_submission(
                    caller,
                    context,
                    delegated_credential,
                    request,
                    idempotency_key,
                    submission,
                )
                .await
            }
            None => {
                self.create(
                    caller,
                    context,
                    delegated_credential,
                    request,
                    idempotency_key,
                )
                .await
            }
        }?;
        Ok(AgentLifecycleCreateOutcome::InFlight(receipt))
    }

    async fn create_with_submission(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        idempotency_key: &str,
        submission: super::creation_outcomes::Submission,
    ) -> Result<AgentLifecycleCreateReceipt, AgentLifecycleProvisioningError> {
        if submission.fence.is_some() || submission.replay_operation_id.is_some() {
            return Err(AgentLifecycleProvisioningError::Unavailable);
        }
        self.create(
            caller,
            context,
            delegated_credential,
            request,
            idempotency_key,
        )
        .await
    }
    async fn desktop_capability(
        &self,
        _caller: &Caller,
        _context: Option<&CallerContext>,
        _scope: super::DesktopCreationScope,
    ) -> Result<
        layer2_core::sandbox::desktop_creation::DesktopCapability,
        AgentLifecycleProvisioningError,
    > {
        Ok(
            layer2_core::sandbox::desktop_creation::DesktopCapability::unavailable(
                "This service does not support desktop creation.",
            ),
        )
    }

    async fn create(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        idempotency_key: &str,
    ) -> Result<AgentLifecycleCreateReceipt, AgentLifecycleProvisioningError>;
}
