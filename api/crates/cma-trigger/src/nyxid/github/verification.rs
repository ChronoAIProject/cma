//! Live owner-bound GitHub scope and repository verification.

use tokio::time::{timeout_at, Instant};

use super::{
    inventory::{
        github_default_binding, github_exact_binding, GitHubDefaultBinding, GitHubProviderDetail,
    },
    inventory_rules::GitHubEvidenceState,
    repository::{GitHubRepositoryEvidence, GitHubRepositoryRequest, GitHubScopeObservation},
    valid_browser_id,
    verification_rules::{
        github_verification_connection, github_verification_scope, GitHubVerificationScope,
    },
    NyxidTransport, ServiceConnectionError,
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
    /// Require satisfied live scope for the exact owner-visible connection.
    // formal: blocked — await the verified owner OAuth observation before
    // applying its recorded scope disposition to the caller.
    pub async fn require_github_owner_scope(
        &self,
        credential: &str,
        service_slug: &str,
        connection_id: &str,
        public_write: Option<bool>,
        deadline: Instant,
    ) -> Result<GitHubOwnerScope, ServiceConnectionError> {
        let scope = self
            .github_owner_scope(
                credential,
                service_slug,
                connection_id,
                public_write,
                deadline,
            )
            .await?;
        if scope.satisfied {
            Ok(scope)
        } else {
            Err(ServiceConnectionError::Refused)
        }
    }

    /// Observe an exact connection. The compatibility path without an explicit
    /// operation requires the provider detail to report full repository scope.
    // formal: blocked — Tokio deadline and awaited reqwest owner evidence | github_verification_scope, github_scope_intersection and github_exact_evidence | github_owner_scope_checks_compatibility_and_exact_binding_before_live_observation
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
            let scopes: Vec<_> = detail
                .granted_scopes
                .iter()
                .flatten()
                .map(String::as_str)
                .collect();
            let public_write = match github_verification_scope(
                public_write,
                catalog_id.as_bytes(),
                active,
                &scopes,
            ) {
                GitHubVerificationScope::Read => false,
                GitHubVerificationScope::PublicWrite => true,
                GitHubVerificationScope::Refused => return Err(ServiceConnectionError::Refused),
            };
            let satisfied = self
                .github_live_scope(
                    credential,
                    &catalog_id,
                    GitHubScopeObservation {
                        connection_id: &detail.id,
                        active_oauth: active,
                        scopes: detail.granted_scopes.as_deref(),
                    },
                    public_write,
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
    // formal: blocked — Awaited reqwest reads of the owner, OAuth, repository and reference | github_verification_connection, github_default_evidence and github_repository_usable | github_owner_repository_does_not_recover_from_an_invalid_retained_id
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
        let id = match github_verification_connection(
            request.retained_connection,
            request.requested_connection,
        ) {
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

    // formal: blocked — Select a deserialized owner row before the awaited reqwest detail read | github_exact_evidence and github_detail_binding | github_owner_scope_checks_compatibility_and_exact_binding_before_live_observation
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
