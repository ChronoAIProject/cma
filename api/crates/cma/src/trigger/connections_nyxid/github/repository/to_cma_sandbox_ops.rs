//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(crate) struct VerifiedGitHubRepository {
    pub(crate) connection_id: String,
    pub(crate) commit: String,
    pub(crate) repository: String,
}

pub(crate) enum GitHubRepositoryCheck {
    Verified(VerifiedGitHubRepository),
    Scope(GitHubScopeCheck),
    RepositoryUnavailable,
    ReferenceUnavailable,
}
