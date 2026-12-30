//! Live owner-bound GitHub scope and repository verification.

use tokio::time::{timeout_at, Instant};

use super::{
    inventory::{
        github_default_binding, github_exact_binding, GitHubDefaultBinding, GitHubProviderDetail,
    },
    inventory_rules::GitHubEvidenceState,
    repository::{GitHubRepositoryEvidence, GitHubRepositoryRequest, GitHubScopeObservation},
    valid_browser_id, NyxidTransport, ServiceConnectionError,
};
use crate::nyxid::{
    protocol::{malformed, UserServiceRow},
    unavailable, PROVIDER_UNAVAILABLE,
};

/// Live OAuth evidence for the exact owner-visible connection.
#[derive(Debug, PartialEq, Eq)]
pub struct GitHubOwnerScope {
    pub catalog_id: String,
    pub connection_id: String,
    pub satisfied: bool,
}

/// Repository verification inputs before resolving the owner connection.
pub struct GitHubOwnerRepositoryRequest<'a> {
    pub retained_connection: Option<&'a str>,
    pub requested_connection: Option<&'a str>,
    pub repository: GitHubRepositoryRequest<'a>,
}

/// Owner connection selection and the repository evidence available through it.
#[derive(Debug, PartialEq, Eq)]
pub enum GitHubOwnerRepositoryEvidence {
    MissingConnection,
    Observed {
        connection_id: String,
        evidence: GitHubRepositoryEvidence,
    },
}

impl NyxidTransport<'_> {
    /// Observe an exact connection. The compatibility path without an explicit
    /// operation requires the provider detail to report full repository scope.
    pub async fn github_owner_scope(
        &self,
        credential: &str,
        service_slug: &str,
        connection_id: &str,
        public_write: Option<bool>,
        deadline: Instant,
    ) -> Result<GitHubOwnerScope, ServiceConnectionError> {
        if !valid_browser_id(connection_id) {
            return Err(ServiceConnectionError::Refused);
        }
        timeout_at(deadline, async {
            let (catalog_id, rows) = self
                .github_source(credential, service_slug, deadline)
                .await?;
            let detail = self
                .github_owner_detail(credential, connection_id, &catalog_id, &rows, deadline)
                .await?;
            let active = detail.state == GitHubEvidenceState::Active;
            if public_write.is_none()
                && (!valid_browser_id(&catalog_id)
                    || !active
                    || !detail
                        .granted_scopes
                        .as_deref()
                        .is_some_and(|scopes| scopes.iter().any(|scope| scope == "repo")))
            {
                return Err(ServiceConnectionError::Refused);
            }
            let satisfied = self
                .github_live_scope(
                    credential,
                    &catalog_id,
                    GitHubScopeObservation {
                        connection_id: &detail.id,
                        active_oauth: active,
                        scopes: detail.granted_scopes.as_deref(),
                    },
                    public_write.unwrap_or(false),
                    deadline,
                )
                .await?;
            Ok(GitHubOwnerScope {
                catalog_id,
                connection_id: detail.id,
                satisfied,
            })
        })
        .await
        .map_err(|_| unavailable(PROVIDER_UNAVAILABLE))?
    }

    /// Select the retained, explicitly requested or unique default connection,
    /// then read scoped repository evidence within the owner's original deadline.
    pub async fn github_owner_repository(
        &self,
        credential: &str,
        service_slug: &str,
        public_write: bool,
        request: GitHubOwnerRepositoryRequest<'_>,
        deadline: Instant,
    ) -> Result<GitHubOwnerRepositoryEvidence, ServiceConnectionError> {
        let (catalog_id, rows) = self
            .github_source(credential, service_slug, deadline)
            .await?;
        let id = match request.retained_connection.or(request.requested_connection) {
            Some(id) if valid_browser_id(id) => id,
            Some(_) => return Err(malformed()),
            None => match github_default_binding(service_slug, &catalog_id, &rows) {
                GitHubDefaultBinding::Exact(id) if valid_browser_id(id) => id,
                GitHubDefaultBinding::Missing => {
                    return Ok(GitHubOwnerRepositoryEvidence::MissingConnection)
                }
                _ => return Err(malformed()),
            },
        };
        let detail = self
            .github_owner_detail(credential, id, &catalog_id, &rows, deadline)
            .await?;
        let evidence = self
            .github_repository_evidence(
                credential,
                &catalog_id,
                GitHubScopeObservation {
                    connection_id: &detail.id,
                    active_oauth: detail.state == GitHubEvidenceState::Active,
                    scopes: detail.granted_scopes.as_deref(),
                },
                public_write,
                request.repository,
                deadline,
            )
            .await?;
        Ok(GitHubOwnerRepositoryEvidence::Observed {
            connection_id: detail.id,
            evidence,
        })
    }

    async fn github_owner_detail(
        &self,
        credential: &str,
        id: &str,
        catalog_id: &str,
        rows: &[UserServiceRow],
        deadline: Instant,
    ) -> Result<GitHubProviderDetail, ServiceConnectionError> {
        let row = github_exact_binding(id, catalog_id, rows)?;
        self.github_detail(credential, id, &row.slug, catalog_id, deadline)
            .await
    }
}
