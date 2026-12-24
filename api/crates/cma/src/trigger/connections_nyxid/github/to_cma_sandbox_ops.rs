//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(crate) struct VerifiedGitHubConnection {
    pub(super) connection_id: String,
    pub(super) catalog_id: String,
    pub(crate) manage_url: String,
}

impl VerifiedGitHubConnection {
    pub(crate) fn id(&self) -> &str {
        &self.connection_id
    }

    pub(crate) fn catalog_id(&self) -> &str {
        &self.catalog_id
    }
}

pub(super) fn accepted_scopes(need: GitHubRepositoryNeed) -> &'static [&'static str] {
    match need {
        GitHubRepositoryNeed::PublicRepositoryWrite => &["public_repo", "repo"],
        GitHubRepositoryNeed::PrivateRepositoryRead => &["repo"],
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum GitHubScopeCheck {
    ScopeSatisfied {
        connection_id: String,
    },
    InsufficientScope {
        connection_id: String,
        required_scope: &'static str,
        manage_url: String,
    },
    MissingConnection,
    VerificationUnavailable,
}

pub(super) fn valid_browser_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
