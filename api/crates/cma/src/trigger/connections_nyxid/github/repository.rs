use super::*;
use cma_trigger::nyxid::github::{
    repository::{GitHubRepositoryEvidence, GitHubRepositoryRequest},
    verification::{GitHubOwnerRepositoryEvidence, GitHubOwnerRepositoryRequest},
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
            let scope = self
                .transport()
                .github_owner_scope(
                    credential.expose(),
                    GITHUB_SERVICE,
                    connection_id,
                    Some(need == GitHubRepositoryNeed::PublicRepositoryWrite),
                    deadline,
                )
                .await?;
            Ok::<_, ServiceConnectionError>(if scope.satisfied {
                GitHubScopeCheck::ScopeSatisfied {
                    connection_id: scope.connection_id,
                }
            } else {
                self.github_insufficient_scope(scope.connection_id, need)
            })
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or(GitHubScopeCheck::VerificationUnavailable)
    }

    fn github_insufficient_scope(
        &self,
        connection_id: String,
        need: GitHubRepositoryNeed,
    ) -> GitHubScopeCheck {
        GitHubScopeCheck::InsufficientScope {
            manage_url: self.github_manage_url(&connection_id),
            connection_id,
            required_scope: required_scope(need),
        }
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
            let need = repository
                .operation
                .unwrap_or(GitHubRepositoryNeed::PrivateRepositoryRead);
            let observed = self
                .transport()
                .github_owner_repository(
                    credential.expose(),
                    GITHUB_SERVICE,
                    need == GitHubRepositoryNeed::PublicRepositoryWrite,
                    GitHubOwnerRepositoryRequest {
                        retained_connection,
                        requested_connection: repository.connection_id.as_deref(),
                        repository: GitHubRepositoryRequest {
                            url: &repository.url,
                            reference: repository.reference.as_deref(),
                            pinned_commit,
                        },
                    },
                    deadline,
                )
                .await?;
            let GitHubOwnerRepositoryEvidence::Observed {
                connection_id,
                evidence,
            } = observed
            else {
                return Ok(GitHubRepositoryCheck::Scope(
                    GitHubScopeCheck::MissingConnection,
                ));
            };
            Ok::<_, ServiceConnectionError>(match evidence {
                GitHubRepositoryEvidence::Verified { commit, repository } => {
                    GitHubRepositoryCheck::Verified(VerifiedGitHubRepository {
                        connection_id,
                        commit,
                        repository,
                    })
                }
                GitHubRepositoryEvidence::InsufficientScope => GitHubRepositoryCheck::Scope(
                    self.github_insufficient_scope(connection_id, need),
                ),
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
