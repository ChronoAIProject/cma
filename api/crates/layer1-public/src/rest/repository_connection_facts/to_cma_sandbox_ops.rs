//! Definitions that move to `cma-sandbox-ops`.

use super::*;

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
