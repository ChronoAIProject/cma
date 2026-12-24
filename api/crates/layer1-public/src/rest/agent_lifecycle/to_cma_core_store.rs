//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentLifecycleTitleMode {
    Automatic,
    Named,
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
