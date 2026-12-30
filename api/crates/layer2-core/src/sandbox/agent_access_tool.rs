//! Narrow runtime tool ports: requesting owner consent grants no service scope.
use super::agent_access::{AgentAccessError, AgentAccessRequest};
use super::agent_access_catalog::{CatalogLookup, CatalogSearch};

pub use cma_sandbox_domain::agent_access_tool_records::AgentAccessProposal;
pub type AgentAccessRequester =
    cma_sandbox_domain::agent_access_tool_records::AgentAccessRequester<super::RuntimeBinding>;

#[async_trait::async_trait]
pub trait AgentAccessToolAuthenticator: Send + Sync {
    /// Pure protocol discovery before the native conversation is confirmed.
    async fn authenticate_setup(&self, capability: &str) -> Result<(), AgentAccessError>;
    /// A confirmed, currently owned Agent and exact original native conversation.
    async fn authenticate(
        &self,
        capability: &str,
    ) -> Result<AgentAccessRequester, AgentAccessError>;
}

#[async_trait::async_trait]
pub trait AgentAccessToolAdmission: Send + Sync {
    fn supports_catalog_lookup(&self) -> bool {
        false
    }

    async fn search_catalog(
        &self,
        _requester: AgentAccessRequester,
        _lookup: CatalogLookup,
    ) -> Result<CatalogSearch, AgentAccessError> {
        Err(AgentAccessError::Unavailable)
    }

    /// Revalidate current requester authority when recording the request.
    /// Retrying the same Agent/request_key must recover the same proposal.
    async fn request(
        &self,
        requester: AgentAccessRequester,
        proposal: AgentAccessProposal,
    ) -> Result<AgentAccessRequest, AgentAccessError>;
}
