use layer1_public::rest::repository_connection_facts::{
    GitHubConnectionSource, GitHubConnectionState, GitHubInventoryStatus,
};
use serde::Serialize;

use super::*;

mod projection;
mod repository;
use cma_trigger::nyxid::github::{
    inventory_rules::GitHubEvidenceState,
    rules::{github_accepted_scopes, github_scope_intersection},
    valid_browser_id, valid_git_scope, GitHubAccount,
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
    binding: Binding,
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

fn scope_satisfied<'a>(need: GitHubRepositoryNeed, scopes: impl Iterator<Item = &'a str>) -> bool {
    let observed: Vec<_> = scopes.collect();
    github_scope_intersection(accepted_scopes(need), &observed)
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

enum Binding {
    Exact(String),
    Missing,
    Unverified,
}

impl GitHubConnections {
    pub(crate) fn scope_check(&self, need: GitHubRepositoryNeed) -> GitHubScopeCheck {
        let id = match &self.binding {
            Binding::Exact(id) => id,
            Binding::Missing => return GitHubScopeCheck::MissingConnection,
            Binding::Unverified => return GitHubScopeCheck::VerificationUnavailable,
        };
        let Some(connection) = self
            .connections
            .as_ref()
            .and_then(|connections| connections.iter().find(|connection| &connection.id == id))
        else {
            return GitHubScopeCheck::VerificationUnavailable;
        };
        let Some(scopes) = &connection.granted_scopes else {
            return GitHubScopeCheck::VerificationUnavailable;
        };
        if !connection.active_oauth || !scopes.iter().all(|scope| valid_git_scope(scope)) {
            return GitHubScopeCheck::VerificationUnavailable;
        }
        if scope_satisfied(need, scopes.iter().map(String::as_str)) {
            GitHubScopeCheck::ScopeSatisfied {
                connection_id: connection.id.clone(),
            }
        } else {
            GitHubScopeCheck::InsufficientScope {
                connection_id: connection.id.clone(),
                required_scope: required_scope(need),
                manage_url: connection.manage_url.clone(),
            }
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
        let credential = self.credential(owner).await;
        let result = match credential {
            Ok(credential) if Instant::now() < deadline => timeout_at(
                deadline,
                self.github_inventory(&credential, deadline, observe_accounts),
            )
            .await
            .ok(),
            _ => None,
        };
        let (binding, connections, inventory_status) = match result {
            Some(Ok((binding, connections))) => {
                (binding, Some(connections), GitHubInventoryStatus::Complete)
            }
            Some(Err(projection::InventoryError::LimitExceeded)) => {
                tracing::debug!("Owner GitHub connection inventory exceeded the choice limit");
                (
                    Binding::Unverified,
                    None,
                    GitHubInventoryStatus::LimitExceeded,
                )
            }
            _ => {
                tracing::debug!("Owner GitHub connection inventory could not be verified");
                (
                    Binding::Unverified,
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
