use super::*;
use crate::rest::{problem_document, problem_response};

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentLifecycleRepositoryRecovery {
    pub connection_id: String,
    pub wait_token: String,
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
        let body = problem_document(status, slug, &self.to_string(), code);
        problem_response(status, body)
    }
}

/// Owner-scoped operation status, phase events and cancellation before allocation.
#[async_trait]
pub trait AgentLifecycleOperationReader: Send + Sync {
    async fn verify_repository_connection(
        &self,
        _caller: &Caller,
        _context: &layer2_core::resource_access::CallerContext,
        _operation_id: &str,
        _selection: AgentLifecycleRepositoryRecovery,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleProvisioningError> {
        Err(AgentLifecycleProvisioningError::Unavailable)
    }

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
