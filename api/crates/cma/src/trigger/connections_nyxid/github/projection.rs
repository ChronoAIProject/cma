use layer1_public::rest::repository_connection_facts::{
    GitHubAccountFact, GitHubAssessment, GitHubConnectionFact, GitHubInventoryFacts,
    GitHubResourceCheckStatus, GitHubScopeStatus,
};
use sha2::{Digest, Sha256};

use super::*;

pub(super) enum InventoryError {
    LimitExceeded,
    Unavailable,
}

impl From<ServiceConnectionError> for InventoryError {
    fn from(_: ServiceConnectionError) -> Self {
        Self::Unavailable
    }
}

impl NyxidServiceConnectionBroker {
    pub(super) async fn github_inventory(
        &self,
        credential: &SecretValue,
        deadline: Instant,
        observe_accounts: bool,
    ) -> Result<(Binding, Vec<GitHubConnection>), InventoryError> {
        let (catalog_id, rows) = self.github_source(credential, deadline).await?;
        let catalog_id = &catalog_id;
        let binding = default_binding(&rows, catalog_id);
        let choices = rows
            .iter()
            .filter(|row| row.is_allowed() && row.catalog_service_id.as_ref() == Some(catalog_id))
            .collect::<Vec<_>>();
        if choices.len() > MAX_CHOICES {
            return Err(InventoryError::LimitExceeded);
        }
        if choices.iter().any(|row| {
            !valid_browser_id(&row.id)
                || rows.iter().filter(|other| other.id == row.id).count() != 1
        }) {
            return Err(InventoryError::Unavailable);
        }

        let choices = choices
            .into_iter()
            .map(|row| {
                let source = match row.credential_source {
                    Some(UserServiceCredentialSource::Personal) => GitHubConnectionSource::Personal,
                    Some(UserServiceCredentialSource::Org { allowed: true }) => {
                        GitHubConnectionSource::Organization
                    }
                    _ => GitHubConnectionSource::Unknown,
                };
                (row.id.clone(), row.slug.clone(), row.is_active, source)
            })
            .collect::<Vec<_>>();
        let observe_accounts = observe_accounts && valid_browser_id(catalog_id);
        let mut connections = futures_util::stream::iter(choices)
            .map(|(id, slug, active, source)| async move {
                let mut connection = self
                    .github_detail(&id, &slug, catalog_id, credential, deadline)
                    .await?;
                connection.active_oauth &= active == Some(true);
                connection.state = match (active, connection.state) {
                    (Some(false), _) | (_, GitHubConnectionState::Inactive) => {
                        GitHubConnectionState::Inactive
                    }
                    (Some(true), GitHubConnectionState::Active) => GitHubConnectionState::Active,
                    _ => GitHubConnectionState::Unknown,
                };
                connection.source = source;
                if observe_accounts && connection.active_oauth {
                    connection.account = self
                        .github_account(credential, catalog_id, &id, deadline)
                        .await;
                }
                Ok::<_, ServiceConnectionError>(connection)
            })
            .buffered(4)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        connections.sort_by(|a, b| a.id.cmp(&b.id));
        Ok((binding, connections))
    }
}

impl GitHubConnections {
    pub(crate) fn manage_url(&self) -> &str {
        &self.manage_url
    }

    pub(crate) fn facts(&self, owner: &SubjectId, checked_at: &str) -> GitHubInventoryFacts {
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
    pub(crate) fn assessment(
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

impl cma_connections::github::RepositoryInventory for GitHubConnections {
    fn report(&self) -> Box<serde_json::value::RawValue> {
        serde_json::value::to_raw_value(self).expect("repository inventory is JSON data")
    }

    fn manage_url(&self) -> &str {
        self.manage_url()
    }

    fn facts(&self, owner: &SubjectId, checked_at: &str) -> GitHubInventoryFacts {
        self.facts(owner, checked_at)
    }

    fn scope_check(
        &self,
        operation: GitHubRepositoryNeed,
    ) -> Box<dyn cma_connections::github::RepositoryScopeEvidence> {
        Box::new(self.scope_check(operation))
    }
}

impl cma_connections::github::RepositoryScopeEvidence for GitHubScopeCheck {
    fn status(&self) -> cma_connections::github::RepositoryScopeStatus {
        use cma_connections::github::RepositoryScopeStatus;
        match self {
            Self::ScopeSatisfied { .. } => RepositoryScopeStatus::Satisfied,
            Self::InsufficientScope { .. } | Self::MissingConnection => {
                RepositoryScopeStatus::NeedsConnection
            }
            Self::VerificationUnavailable => RepositoryScopeStatus::Unavailable,
        }
    }

    fn report(&self, operation: GitHubRepositoryNeed) -> Box<serde_json::value::RawValue> {
        #[derive(Serialize)]
        struct Report<'a> {
            operation: GitHubRepositoryNeed,
            #[serde(flatten)]
            check: &'a GitHubScopeCheck,
        }

        serde_json::value::to_raw_value(&Report {
            operation,
            check: self,
        })
        .expect("repository scope assessment is JSON data")
    }

    fn assessment(
        &self,
        connection_id: &str,
        operation: GitHubRepositoryNeed,
        checked_at: String,
    ) -> Option<GitHubAssessment> {
        self.assessment(connection_id, operation, checked_at)
    }
}
