//! Definitions that move to `cma-connections`.

use super::*;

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
