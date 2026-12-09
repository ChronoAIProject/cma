//! Wire contract for the optional browser repository-access projection.
use layer2_core::{profiles::SandboxProfileRef, AgentId, LaunchId, SandboxId, WorkspaceId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{profiles_openapi_shapes::SandboxProfileReference, GitHubRepositoryNeed};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConnectionTarget {
    SandboxProfile {
        #[schema(value_type = SandboxProfileReference)]
        profile: SandboxProfileRef,
    },
    Sandbox {
        #[schema(value_type = String)]
        id: SandboxId,
    },
    Workspace {
        #[schema(value_type = String)]
        id: WorkspaceId,
    },
    Agent {
        #[schema(value_type = String)]
        id: AgentId,
    },
    AgentAccessRequest {
        id: String,
    },
    AgentServiceAccess {
        #[schema(value_type = String)]
        id: AgentId,
        services: Vec<String>,
    },
    Launch {
        #[schema(value_type = String)]
        id: LaunchId,
    },
}

/// Additive fields in the authenticated, no-store POST /auth/connections/repository-access response.
#[derive(Default, Serialize, ToSchema)]
pub struct RepositoryAccessProjection {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false, value_type = GitHubConnectionFacts)]
    pub ux_v1: Option<GitHubConnectionFacts>,
}

/// Owner-authorized observations. Capability hints do not grant authority.
#[derive(Serialize, ToSchema)]
pub struct GitHubConnectionFacts {
    pub target: ConnectionTarget,
    #[schema(format = DateTime)]
    pub checked_at: String,
    pub inventory: GitHubInventoryFacts,
    pub binding: GitHubBindingFacts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assessment: Option<GitHubAssessment>,
    pub actions: GitHubConnectionActions,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubInventoryFacts {
    pub status: GitHubInventoryStatus,
    /// An empty list indicates no candidates only when status is complete.
    pub connections: Vec<GitHubConnectionFact>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubInventoryStatus {
    Complete,
    Unavailable,
    LimitExceeded,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubConnectionFact {
    pub id: String,
    pub label: String,
    pub state: GitHubConnectionState,
    #[schema(format = DateTime)]
    pub checked_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<GitHubAccountFact>,
    pub source: GitHubConnectionSource,
    #[schema(required = true)]
    pub reported_scopes: Option<Vec<String>>,
    #[schema(required = true)]
    pub observed_scopes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manage_url: Option<String>,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubConnectionState {
    Active,
    Inactive,
    Revoked,
    Unknown,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubConnectionSource {
    Personal,
    Organization,
    Unknown,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubAccountFact {
    pub login: String,
    /// Opaque grouping key scoped to the owner. Connection IDs identify distinct grants.
    pub account_key: String,
}

#[derive(Default, Serialize, ToSchema)]
pub struct GitHubBindingFacts {
    pub state: GitHubBindingState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_connection_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_connection_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = DateTime)]
    pub last_verified_at: Option<String>,
}

#[derive(Default, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubBindingState {
    Unselected,
    Applied,
    Applying,
    #[default]
    Unknown,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubAssessment {
    pub connection_id: String,
    pub operation: GitHubRepositoryNeed,
    pub scope_status: GitHubScopeStatus,
    pub missing_capabilities: Vec<GitHubRepositoryNeed>,
    /// Outer alternatives are ORed. Every scope within an alternative is required.
    pub accepted_scope_sets: Vec<Vec<String>>,
    pub repository_status: GitHubResourceCheckStatus,
    pub reference_status: GitHubResourceCheckStatus,
    #[schema(format = DateTime)]
    pub checked_at: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubScopeStatus {
    Satisfied,
    Insufficient,
    Unknown,
    Unsupported,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubResourceCheckStatus {
    NotChecked,
    Verified,
    Unavailable,
    Unknown,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubConnectionActions {
    pub can_preview: bool,
    pub can_approve_exact_connection: bool,
    pub can_replace_retained_task_connection: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manage_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_connection: Option<GitHubNewConnection>,
}

#[derive(Serialize, ToSchema)]
pub struct GitHubNewConnection {
    pub mode: GitHubNewConnectionMode,
    pub url: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GitHubNewConnectionMode {
    Hosted,
    Console,
}

#[derive(utoipa::OpenApi)]
#[openapi(components(schemas(RepositoryAccessProjection)))]
struct RepositoryAccessSchema;

pub(super) fn document() -> utoipa::openapi::OpenApi {
    use utoipa::OpenApi;
    RepositoryAccessSchema::openapi()
}

#[cfg(test)]
#[path = "repository_connection_facts_tests.rs"]
mod tests;
