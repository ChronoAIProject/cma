//! Observed GitHub connections and scope decisions.

use layer1_public::rest::repository_connection_facts::{
    GitHubAccountFact, GitHubAssessment, GitHubConnectionFact, GitHubConnectionSource,
    GitHubConnectionState, GitHubInventoryFacts, GitHubInventoryStatus, GitHubResourceCheckStatus,
    GitHubScopeStatus,
};
use layer2_core::SubjectId;
use serde::Serialize;
use sha2::{Digest, Sha256};

pub const GITHUB_SERVICE: &str = "api-github";

#[async_trait::async_trait]
pub trait RepositoryAccess: Send + Sync {
    async fn github_connections(
        &self,
        owner: &SubjectId,
        observe_accounts: bool,
    ) -> Option<GitHubConnections>;

    async fn exact_github_scope_check(
        &self,
        owner: &SubjectId,
        connection_id: &str,
        need: GitHubRepositoryNeed,
    ) -> GitHubScopeCheck;
}

#[derive(Serialize)]
pub struct GitHubConnections {
    pub manage_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connections: Option<Vec<GitHubConnection>>,
    #[serde(skip)]
    pub binding: Binding,
    #[serde(skip)]
    pub inventory_status: GitHubInventoryStatus,
}

pub use layer1_public::rest::GitHubRepositoryNeed;

pub fn accepted_scopes(need: GitHubRepositoryNeed) -> &'static [&'static str] {
    match need {
        GitHubRepositoryNeed::PublicRepositoryWrite => &["public_repo", "repo"],
        GitHubRepositoryNeed::PrivateRepositoryRead => &["repo"],
    }
}

pub fn required_scope(need: GitHubRepositoryNeed) -> &'static str {
    accepted_scopes(need)[0]
}

pub fn scope_satisfied<'a>(
    need: GitHubRepositoryNeed,
    mut scopes: impl Iterator<Item = &'a str>,
) -> bool {
    let accepted = accepted_scopes(need);
    scopes.any(|scope| accepted.contains(&scope))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GitHubScopeCheck {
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

pub enum Binding {
    Exact(String),
    Missing,
    Unverified,
}

impl GitHubConnections {
    pub fn scope_check(&self, need: GitHubRepositoryNeed) -> GitHubScopeCheck {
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
pub struct GitHubConnection {
    pub id: String,
    pub label: String,
    pub granted_scopes: Option<Vec<String>>,
    pub manage_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<GitHubAccount>,
    #[serde(skip)]
    pub active_oauth: bool,
    #[serde(skip)]
    pub state: GitHubConnectionState,
    #[serde(skip)]
    pub source: GitHubConnectionSource,
}

#[derive(Serialize)]
pub struct GitHubAccount {
    pub login: String,
    pub observed_scopes: Option<Vec<String>>,
    #[serde(skip)]
    pub id: u64,
}

impl GitHubConnections {
    pub fn manage_url(&self) -> &str {
        &self.manage_url
    }

    pub fn facts(&self, owner: &SubjectId, checked_at: &str) -> GitHubInventoryFacts {
        GitHubInventoryFacts {
            status: self.inventory_status,
            connections: self
                .connections
                .iter()
                .flatten()
                .map(|row| GitHubConnectionFact {
                    id: row.id.clone(),
                    label: row.label.clone(),
                    state: row.state,
                    checked_at: checked_at.to_owned(),
                    account: row.account.as_ref().map(|account| GitHubAccountFact {
                        login: account.login.clone(),
                        account_key: account_key(owner, account.id),
                    }),
                    source: row.source,
                    reported_scopes: row.granted_scopes.clone(),
                    observed_scopes: row
                        .account
                        .as_ref()
                        .and_then(|account| account.observed_scopes.clone()),
                    manage_url: Some(row.manage_url.clone()),
                })
                .collect(),
        }
    }
}

impl GitHubScopeCheck {
    pub fn assessment(
        &self,
        connection_id: &str,
        operation: GitHubRepositoryNeed,
        checked_at: String,
    ) -> Option<GitHubAssessment> {
        if !valid_browser_id(connection_id) {
            return None;
        }
        let (scope_status, missing_capabilities) = match self {
            Self::ScopeSatisfied { connection_id: id } if id == connection_id => {
                (GitHubScopeStatus::Satisfied, Vec::new())
            }
            Self::InsufficientScope {
                connection_id: id, ..
            } if id == connection_id => (GitHubScopeStatus::Insufficient, vec![operation]),
            _ => (GitHubScopeStatus::Unknown, Vec::new()),
        };
        let accepted_scope_sets = accepted_scopes(operation)
            .iter()
            .map(|scope| vec![(*scope).to_owned()])
            .collect();
        Some(GitHubAssessment {
            connection_id: connection_id.to_owned(),
            operation,
            scope_status,
            missing_capabilities,
            accepted_scope_sets,
            repository_status: GitHubResourceCheckStatus::NotChecked,
            reference_status: GitHubResourceCheckStatus::NotChecked,
            checked_at,
        })
    }
}

fn account_key(owner: &SubjectId, id: u64) -> String {
    let mut hash = Sha256::new();
    hash.update(b"cma/github-account/v1\0");
    hash.update(id.to_be_bytes());
    hash.update(owner.as_str().as_bytes());
    format!("{:x}", hash.finalize())
}

pub fn valid_git_scope(scope: &str) -> bool {
    !scope.is_empty()
        && scope
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-'))
}

pub fn valid_browser_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}
