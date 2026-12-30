use layer1_public::rest::repository_connection_facts::{
    GitHubConnectionSource, GitHubConnectionState, GitHubInventoryStatus,
};
use serde::Serialize;

use super::*;

mod projection;
mod repository;
use cma_trigger::nyxid::github::{
    choices::{GitHubInventoryBinding, GitHubInventoryError},
    inventory_rules::GitHubEvidenceState,
    recorded_scope::{
        github_recorded_inventory_scope, GitHubRecordedConnection, GitHubRecordedInventoryScope,
    },
    rules::github_accepted_scopes,
    valid_browser_id, GitHubAccount,
};
pub(crate) use repository::GitHubRepositoryCheck;

pub(crate) use cma_connections::github::GITHUB_SERVICE;

pub(crate) struct VerifiedGitHubConnection {
    connection_id: String,
    catalog_id: String,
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

#[derive(Serialize)]
pub(crate) struct GitHubConnections {
    manage_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    connections: Option<Vec<GitHubConnection>>,
    #[serde(skip)]
    binding: GitHubInventoryBinding,
    #[serde(skip)]
    inventory_status: GitHubInventoryStatus,
}

pub(crate) use layer1_public::rest::GitHubRepositoryNeed;

fn accepted_scopes(need: GitHubRepositoryNeed) -> &'static [&'static str] {
    github_accepted_scopes(need == GitHubRepositoryNeed::PublicRepositoryWrite)
}

fn required_scope(need: GitHubRepositoryNeed) -> &'static str {
    accepted_scopes(need)[0]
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

impl GitHubConnections {
    pub(crate) fn scope_check(&self, need: GitHubRepositoryNeed) -> GitHubScopeCheck {
        let connections = self.connections.as_deref().unwrap_or_default();
        let recorded: Vec<_> = connections
            .iter()
            .map(|connection| GitHubRecordedConnection {
                id: &connection.id,
                active_oauth: connection.active_oauth,
                scopes: connection.granted_scopes.as_deref(),
            })
            .collect();
        match github_recorded_inventory_scope(
            &self.binding,
            &recorded,
            need == GitHubRepositoryNeed::PublicRepositoryWrite,
        ) {
            GitHubRecordedInventoryScope::Satisfied(index) => GitHubScopeCheck::ScopeSatisfied {
                connection_id: connections[index].id.clone(),
            },
            GitHubRecordedInventoryScope::Insufficient(index) => {
                GitHubScopeCheck::InsufficientScope {
                    connection_id: connections[index].id.clone(),
                    required_scope: required_scope(need),
                    manage_url: connections[index].manage_url.clone(),
                }
            }
            GitHubRecordedInventoryScope::MissingConnection => GitHubScopeCheck::MissingConnection,
            GitHubRecordedInventoryScope::Unavailable => GitHubScopeCheck::VerificationUnavailable,
        }
    }
}

#[derive(Serialize)]
struct GitHubConnection {
    id: String,
    label: String,
    granted_scopes: Option<Vec<String>>,
    manage_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<GitHubAccount>,
    #[serde(skip)]
    active_oauth: bool,
    #[serde(skip)]
    state: GitHubConnectionState,
    #[serde(skip)]
    source: GitHubConnectionSource,
}

impl NyxidServiceConnectionBroker {
    pub(crate) async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> GitHubConnections {
        let manage_url = self
            .browser_origin
            .join("/keys")
            .expect("valid HTTPS origin");
        let deadline = Instant::now() + PROVIDER_HTTP_TIMEOUT;
        let credential = self.credential(owner).await.ok();
        let result = self
            .transport()
            .github_inventory_until(
                credential.as_ref().map(SecretValue::expose),
                GITHUB_SERVICE,
                deadline,
                observe_accounts,
            )
            .await;
        let (binding, connections, inventory_status) = match result {
            Ok(inventory) => {
                let (binding, connections) = self.project_github_inventory(inventory);
                (binding, Some(connections), GitHubInventoryStatus::Complete)
            }
            Err(GitHubInventoryError::LimitExceeded) => {
                tracing::debug!("Owner GitHub connection inventory exceeded the choice limit");
                (
                    GitHubInventoryBinding::Unverified,
                    None,
                    GitHubInventoryStatus::LimitExceeded,
                )
            }
            Err(GitHubInventoryError::Unavailable) => {
                tracing::debug!("Owner GitHub connection inventory could not be verified");
                (
                    GitHubInventoryBinding::Unverified,
                    None,
                    GitHubInventoryStatus::Unavailable,
                )
            }
        };
        GitHubConnections {
            manage_url: manage_url.to_string(),
            connections,
            binding,
            inventory_status,
        }
    }

    #[cfg(test)]
    pub(in crate::trigger) async fn verify_github_repo_connection(
        &self,
        owner: &SubjectId,
        connection_id: &str,
    ) -> Result<VerifiedGitHubConnection, ServiceConnectionError> {
        let deadline = Instant::now() + PROVIDER_HTTP_TIMEOUT;
        timeout_at(deadline, async {
            let credential = self.credential(owner).await?;
            self.verify_github_repo_token(&credential, connection_id, deadline)
                .await
        })
        .await
        .map_err(|_| unavailable(PROVIDER_UNAVAILABLE))?
    }

    pub(super) async fn verify_github_repo_token(
        &self,
        credential: &SecretValue,
        connection_id: &str,
        deadline: Instant,
    ) -> Result<VerifiedGitHubConnection, ServiceConnectionError> {
        self.verify_github_token_for(credential, connection_id, None, deadline)
            .await
    }

    pub(super) async fn verify_github_token_for(
        &self,
        credential: &SecretValue,
        connection_id: &str,
        need: Option<GitHubRepositoryNeed>,
        deadline: Instant,
    ) -> Result<VerifiedGitHubConnection, ServiceConnectionError> {
        let scope = self
            .transport()
            .github_owner_scope(
                credential.expose(),
                GITHUB_SERVICE,
                connection_id,
                need.map(|need| need == GitHubRepositoryNeed::PublicRepositoryWrite),
                deadline,
            )
            .await?;
        if !scope.satisfied {
            return Err(ServiceConnectionError::Refused);
        }
        Ok(VerifiedGitHubConnection {
            manage_url: self.github_manage_url(&scope.connection_id),
            connection_id: scope.connection_id,
            catalog_id: scope.catalog_id,
        })
    }

    fn github_manage_url(&self, id: &str) -> String {
        self.browser_origin
            .join(&format!("/keys/{id}"))
            .expect("validated connection ID")
            .to_string()
    }
}
