//! Owner-approved access requests from a running Agent.
use crate::{resource_access::CallerContext, AgentId, Caller};

pub const CATALOG_SLUG_COLLISION_CODE: &str = "agent_access_catalog_slug_collision";

pub use cma_sandbox_domain::agent_access::AgentAccessStatus;

pub use cma_sandbox_domain::agent_access_records::{
    AgentAccessError, AgentAccessRequest, GithubApprovalContext, GithubConnectionApproval,
};

/// Request-only evidence. An agent key never supplies execution authority.
#[derive(Clone)]
pub struct ApprovingKey {
    pub key_id: String,
    pub key_sha256: String,
    pub expires_at: Option<std::time::SystemTime>,
}

#[derive(Clone)]
pub struct SignedApprover {
    pub owner: crate::SubjectId,
    pub expires_at: std::time::SystemTime,
    /// Absent only for an explicit, verified personal sign-in.
    pub key: Option<ApprovingKey>,
}

pub enum ApprovalCredential<'a> {
    Credential(&'a str),
    Signed(SignedApprover),
}

/// Public interfaces project this durable service; a tool can only request
/// access. Only an authenticated owner command may authorize a scope change.
#[async_trait::async_trait]
pub trait AgentAccessRequests: Send + Sync {
    async fn list(
        &self,
        caller: &Caller,
        agent: &AgentId,
    ) -> Result<Vec<AgentAccessRequest>, AgentAccessError>;
    async fn approve(
        &self,
        context: &CallerContext,
        credential: ApprovalCredential<'_>,
        agent: &AgentId,
        request: &str,
        services: Vec<String>,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError>;
    #[allow(clippy::too_many_arguments)]
    async fn approve_github_connection(
        &self,
        _context: &CallerContext,
        _credential: &str,
        _agent: &AgentId,
        _request: &str,
        _services: Vec<String>,
        _choice: GithubConnectionApproval,
        _key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        Err(AgentAccessError::Unavailable)
    }
    async fn replace_services(
        &self,
        _context: &CallerContext,
        _credential: &str,
        _agent: &AgentId,
        _services: Vec<String>,
        _expected_services: Vec<String>,
        _key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError> {
        Err(AgentAccessError::Unavailable)
    }
    async fn deny(
        &self,
        caller: &Caller,
        agent: &AgentId,
        request: &str,
        key: &str,
    ) -> Result<AgentAccessRequest, AgentAccessError>;
}

// formal: blocked — Specialize the checked generic selection with the legacy thiserror-derived AgentAccessError::Invalid. | cross-crate call | Sandbox Domain proves the generic selection. This function supplies the legacy error. | legacy_agent_access_service_selection_keeps_invalid_error
pub fn validate_access_services(services: &[String]) -> Result<(), AgentAccessError> {
    cma_sandbox_domain::validate_access_services(services, AgentAccessError::Invalid)
}
