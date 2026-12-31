//! Repository observations returned by the connection provider.

use serde::Serialize;

use super::GitHubRepositoryNeed;

#[derive(Serialize)]
pub struct GitHubInventoryFacts {
    pub status: GitHubInventoryStatus,
    /// An empty list indicates no candidates only when status is complete.
    pub connections: Vec<GitHubConnectionFact>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubInventoryStatus {
    Complete,
    Unavailable,
    LimitExceeded,
}

#[derive(Serialize)]
pub struct GitHubConnectionFact {
    pub id: String,
    pub label: String,
    pub state: GitHubConnectionState,
    pub checked_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<GitHubAccountFact>,
    pub source: GitHubConnectionSource,
    pub reported_scopes: Option<Vec<String>>,
    pub observed_scopes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manage_url: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubConnectionState {
    Active,
    Inactive,
    Revoked,
    Unknown,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubConnectionSource {
    Personal,
    Organization,
    Unknown,
}

#[derive(Serialize)]
pub struct GitHubAccountFact {
    pub login: String,
    /// Opaque grouping key scoped to the owner. Connection IDs identify distinct grants.
    pub account_key: String,
}

#[derive(Default, Serialize)]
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
    pub last_verified_at: Option<String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubBindingState {
    Unselected,
    Applied,
    Applying,
    #[default]
    Unknown,
}

#[derive(Serialize)]
pub struct GitHubAssessment {
    pub connection_id: String,
    pub operation: GitHubRepositoryNeed,
    pub scope_status: GitHubScopeStatus,
    pub missing_capabilities: Vec<GitHubRepositoryNeed>,
    /// Outer alternatives are ORed. Every scope within an alternative is required.
    pub accepted_scope_sets: Vec<Vec<String>>,
    pub repository_status: GitHubResourceCheckStatus,
    pub reference_status: GitHubResourceCheckStatus,
    pub checked_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubScopeStatus {
    Satisfied,
    Insufficient,
    Unknown,
    Unsupported,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubResourceCheckStatus {
    NotChecked,
    Verified,
    Unavailable,
    Unknown,
}
