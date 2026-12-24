//! Definitions that move to `cma-trigger`.

use super::*;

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
