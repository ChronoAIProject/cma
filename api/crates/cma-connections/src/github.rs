//! Observed repository access supplied by the connection provider.

use layer2_core::SubjectId;
use serde_json::value::RawValue;

pub use crate::rules::RepositoryScopeStatus;
pub use layer2_core::sandbox::RepositoryCredentialRequirement as GitHubRepositoryNeed;

mod facts;
pub use facts::{
    GitHubAccountFact, GitHubAssessment, GitHubBindingFacts, GitHubBindingState,
    GitHubConnectionFact, GitHubConnectionSource, GitHubConnectionState, GitHubInventoryFacts,
    GitHubInventoryStatus, GitHubResourceCheckStatus, GitHubScopeStatus,
};

pub const GITHUB_SERVICE: &str = "api-github";

#[async_trait::async_trait]
pub trait RepositoryAccess: Send + Sync {
    async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> Option<Box<dyn RepositoryInventory>>;

    async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: GitHubRepositoryNeed,
    ) -> Box<dyn RepositoryScopeEvidence>;
}

pub trait RepositoryInventory: Send + Sync {
    /// The provider's existing browser report, embedded as JSON.
    fn report(&self) -> Box<RawValue>;
    fn manage_url(&self) -> &str;
    fn facts(&self, owner: &SubjectId, checked_at: &str) -> GitHubInventoryFacts;
    fn scope_check(&self, need: GitHubRepositoryNeed) -> Box<dyn RepositoryScopeEvidence>;
}

pub trait RepositoryScopeEvidence: Send + Sync {
    fn status(&self) -> RepositoryScopeStatus;
    /// The provider's existing scope report with the requested operation.
    fn report(&self, operation: GitHubRepositoryNeed) -> Box<RawValue>;
    fn assessment(
        &self,
        connection_id: &str,
        operation: GitHubRepositoryNeed,
        checked_at: String,
    ) -> Option<GitHubAssessment>;
}
