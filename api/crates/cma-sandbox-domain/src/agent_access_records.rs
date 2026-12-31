use cma_types::{AgentId, SandboxId, ServiceId};
use serde::{Deserialize, Serialize};

use super::agent_access::AgentAccessStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct AgentAccessRequest {
    pub id: String,
    pub agent_id: AgentId,
    pub status: AgentAccessStatus,
    pub services: Vec<String>,
    pub reason: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub conversation_sequence: Option<u64>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub retry_of: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub error: Option<String>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub github_approval: Option<GithubApprovalContext>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct GithubApprovalContext {
    pub sandbox_id: SandboxId,
    pub sandbox_name: String,
    pub other_agents: Vec<AgentId>,
    pub current_user_service_id: Option<String>,
    pub scope_revision: u64,
    pub credential_generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubConnectionApproval {
    pub sandbox_id: SandboxId,
    pub user_service_id: String,
    pub scope_revision: u64,
    pub credential_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AgentAccessError {
    #[cfg_attr(not(verus_keep_ghost), error("account deletion is in progress"))]
    AccountDeletionInProgress,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("this access request is not available to the caller")
    )]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the caller cannot manage this Agent's service access")
    )]
    Forbidden,
    #[cfg_attr(not(verus_keep_ghost), error("use a direct owner access token or owner sign-in; runtime and delegated credentials cannot manage service access"))]
    OwnerAuthorityRequired,
    #[cfg_attr(not(verus_keep_ghost), error("connect the requested services and authorize their backing resources in the identity provider, then retry with an owner access token"))]
    ServiceConnectionRequired,
    #[cfg_attr(not(verus_keep_ghost), error("the access request is invalid"))]
    Invalid,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("this access request has already changed")
    )]
    Conflict,
    #[cfg_attr(not(verus_keep_ghost), error("GitHub access changed before approval. Review the current Sandbox and choose a connection again."))]
    StaleGithubApproval,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the service is no longer listed for access requests")
    )]
    CatalogUnlisted,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the service listing changed before access was approved")
    )]
    CatalogChanged,
    #[cfg_attr(not(verus_keep_ghost), error(
        "Remove the conflicting personal service before granting access to the official service."
    ))]
    CatalogSlugCollision,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the requestable service catalog is temporarily unavailable")
    )]
    CatalogUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("service access is temporarily unavailable")
    )]
    Unavailable,
}

/// Original refusal returned when Agent command authority cannot be retained.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CommandAuthorizationError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("refresh the sign-in before submitting a command")
    )]
    RenewalRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the authority that admitted this command is no longer available")
    )]
    Revoked,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("current command authority could not be verified")
    )]
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CatalogBinding {
    pub slug: ServiceId,
    pub catalog_id: String,
    pub approval_fingerprint: String,
}
