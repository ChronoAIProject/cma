use super::*;
use cma_trigger::nyxid::github::repository::{
    GitHubRepositoryEvidence, GitHubRepositoryRequest, GitHubScopeObservation,
};
use layer1_public::rest::AgentLifecycleRepository;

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

impl NyxidServiceConnectionBroker {
    /// Check the provider's live OAuth observation for an explicitly requested
    /// owner connection. An inventory and detail disagreement stays unknown.
    pub(in crate::trigger) async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: GitHubRepositoryNeed,
    ) -> GitHubScopeCheck {
        if !valid_browser_id(connection_id) {
            return GitHubScopeCheck::VerificationUnavailable;
        }
        let deadline = Instant::now() + PROVIDER_HTTP_TIMEOUT;
        timeout_at(deadline, async {
            let credential = self.credential(owner).await?;
            let (catalog_id, rows) = self.github_source(&credential, deadline).await?;
            let row = exact_github_row(connection_id, &catalog_id, &rows)?;
            let detail = self
                .github_detail(connection_id, &row.slug, &catalog_id, &credential, deadline)
                .await?;
            self.observe_scope(&credential, &catalog_id, &detail, need, deadline)
                .await
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(GitHubScopeCheck::VerificationUnavailable)
    }

    pub(super) async fn observe_scope(
        &self,
        credential: &SecretValue,
        catalog_id: &str,
        detail: &GitHubConnection,
        need: GitHubRepositoryNeed,
        deadline: Instant,
    ) -> Result<GitHubScopeCheck, ServiceConnectionError> {
        let satisfied = self
            .transport()
            .github_live_scope(
                credential.expose(),
                catalog_id,
                GitHubScopeObservation {
                    connection_id: &detail.id,
                    active_oauth: detail.active_oauth,
                    scopes: detail.granted_scopes.as_deref(),
                },
                need == GitHubRepositoryNeed::PublicRepositoryWrite,
                deadline,
            )
            .await?;
        Ok::<_, ServiceConnectionError>(if satisfied {
            GitHubScopeCheck::ScopeSatisfied {
                connection_id: detail.id.clone(),
            }
        } else {
            GitHubScopeCheck::InsufficientScope {
                connection_id: detail.id.clone(),
                required_scope: required_scope(need),
                manage_url: detail.manage_url.clone(),
            }
        })
    }

    pub(in crate::trigger) async fn verify_github_repository(
        &self,
        owner: &SubjectId,
        repository: &AgentLifecycleRepository,
        retained_connection: Option<&str>,
        pinned_commit: Option<&str>,
    ) -> GitHubRepositoryCheck {
        let deadline = Instant::now() + PROVIDER_HTTP_TIMEOUT;
        timeout_at(deadline, async {
            let credential = self.credential(owner).await?;
            let (catalog_id, rows) = self.github_source(&credential, deadline).await?;
            let id = match retained_connection.or(repository.connection_id.as_deref()) {
                Some(id) if valid_browser_id(id) => id.to_owned(),
                Some(_) => return Err(malformed()),
                None => match default_binding(&rows, &catalog_id) {
                    Binding::Exact(id) if valid_browser_id(&id) => id,
                    Binding::Missing => {
                        return Ok(GitHubRepositoryCheck::Scope(
                            GitHubScopeCheck::MissingConnection,
                        ));
                    }
                    _ => return Err(malformed()),
                },
            };
            let row = exact_github_row(&id, &catalog_id, &rows)?;
            let detail = self
                .github_detail(&id, &row.slug, &catalog_id, &credential, deadline)
                .await?;
            let need = repository
                .operation
                .unwrap_or(GitHubRepositoryNeed::PrivateRepositoryRead);
            let evidence = self
                .transport()
                .github_repository_evidence(
                    credential.expose(),
                    &catalog_id,
                    GitHubScopeObservation {
                        connection_id: &detail.id,
                        active_oauth: detail.active_oauth,
                        scopes: detail.granted_scopes.as_deref(),
                    },
                    need == GitHubRepositoryNeed::PublicRepositoryWrite,
                    GitHubRepositoryRequest {
                        url: &repository.url,
                        reference: repository.reference.as_deref(),
                        pinned_commit,
                    },
                    deadline,
                )
                .await?;
            Ok(match evidence {
                GitHubRepositoryEvidence::Verified { commit, repository } => {
                    GitHubRepositoryCheck::Verified(VerifiedGitHubRepository {
                        connection_id: id,
                        commit,
                        repository,
                    })
                }
                GitHubRepositoryEvidence::InsufficientScope => {
                    GitHubRepositoryCheck::Scope(GitHubScopeCheck::InsufficientScope {
                        connection_id: detail.id,
                        required_scope: required_scope(need),
                        manage_url: detail.manage_url,
                    })
                }
                GitHubRepositoryEvidence::RepositoryUnavailable => {
                    GitHubRepositoryCheck::RepositoryUnavailable
                }
                GitHubRepositoryEvidence::ReferenceUnavailable => {
                    GitHubRepositoryCheck::ReferenceUnavailable
                }
            })
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(GitHubRepositoryCheck::Scope(
            GitHubScopeCheck::VerificationUnavailable,
        ))
    }
}
