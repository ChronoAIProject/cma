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

mod to_cma_core_store;
pub use to_cma_core_store::AgentLifecycleConnectionRequired;
pub use to_cma_core_store::AgentLifecycleEventView;
pub use to_cma_core_store::AgentLifecycleFailure;
pub use to_cma_core_store::AgentLifecycleImageReference;
pub use to_cma_core_store::AgentLifecycleOperationView;
pub use to_cma_core_store::AgentLifecyclePermissions;
pub use to_cma_core_store::AgentLifecycleProfile;
pub use to_cma_core_store::AgentLifecycleRepository;
pub use to_cma_core_store::AgentLifecycleSkill;
pub use to_cma_core_store::AgentLifecycleTitleMode;
pub use to_cma_core_store::GitHubRepositoryNeed;
pub use to_cma_core_store::RepositoryAccessRefusal;
pub use to_cma_core_store::RepositoryScopeRepair;
mod to_cma_sandbox_ops;
pub use to_cma_sandbox_ops::AgentLifecycleCreateOutcome;
pub use to_cma_sandbox_ops::AgentLifecycleCreateReceipt;

#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleCreateRequest {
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

/// The original caller input and any authority supplied by the creation proof.
pub struct AgentLifecycleCreateSubmission<'a> {
    pub request: AgentLifecycleCreateRequest,
    pub idempotency_key: &'a str,
    /// Raw HTTP body hash. The admission ledger hashes canonical caller input separately.
    pub wire_fingerprint: [u8; 32],
    pub proof: Option<super::creation_outcomes::Submission>,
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
