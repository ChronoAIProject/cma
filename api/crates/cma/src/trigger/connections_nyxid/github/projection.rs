use layer1_public::rest::repository_connection_facts::{
    GitHubAccountFact, GitHubAssessment, GitHubConnectionFact, GitHubInventoryFacts,
    GitHubResourceCheckStatus, GitHubScopeStatus,
};
use sha2::{Digest, Sha256};

use super::*;
use cma_trigger::nyxid::github::{
    choices::{GitHubInventory, GitHubInventoryError},
    choices_rules::GitHubChoiceSource,
    recorded_scope_rules::{
        github_recorded_scope_assessment, GitHubRecordedScopeEvidence, GitHubRecordedScopeStatus,
    },
};

pub(super) enum InventoryError {
    LimitExceeded,
    Unavailable,
}

impl NyxidServiceConnectionBroker {
    pub(super) async fn github_inventory(
        &self,
        credential: &SecretValue,
        deadline: Instant,
        observe_accounts: bool,
    ) -> Result<(GitHubInventoryBinding, Vec<GitHubConnection>), InventoryError> {
        let GitHubInventory {
            binding,
            connections,
        } = self
            .transport()
            .github_inventory(
                credential.expose(),
                GITHUB_SERVICE,
                deadline,
                observe_accounts,
            )
            .await
            .map_err(|error| match error {
                GitHubInventoryError::LimitExceeded => InventoryError::LimitExceeded,
                GitHubInventoryError::Unavailable => InventoryError::Unavailable,
            })?;
        let connections = connections
            .into_iter()
            .map(|connection| GitHubConnection {
                manage_url: self.github_manage_url(&connection.detail.id),
                id: connection.detail.id,
                label: connection.detail.label,
                granted_scopes: connection.detail.granted_scopes,
                account: connection.account,
                active_oauth: connection.detail.state == GitHubEvidenceState::Active,
                state: match connection.detail.state {
                    GitHubEvidenceState::Active => GitHubConnectionState::Active,
                    GitHubEvidenceState::Inactive => GitHubConnectionState::Inactive,
                    GitHubEvidenceState::Unknown => GitHubConnectionState::Unknown,
                },
                source: match connection.source {
                    GitHubChoiceSource::Personal => GitHubConnectionSource::Personal,
                    GitHubChoiceSource::Organization => GitHubConnectionSource::Organization,
                    GitHubChoiceSource::Unknown => GitHubConnectionSource::Unknown,
                },
            })
            .collect();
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
        let evidence = match self {
            Self::ScopeSatisfied { connection_id } => {
                GitHubRecordedScopeEvidence::Satisfied(connection_id)
            }
            Self::InsufficientScope { connection_id, .. } => {
                GitHubRecordedScopeEvidence::Insufficient(connection_id)
            }
            Self::MissingConnection | Self::VerificationUnavailable => {
                GitHubRecordedScopeEvidence::Unavailable
            }
        };
        let status = github_recorded_scope_assessment(
            connection_id,
            valid_browser_id(connection_id),
            evidence,
        )?;
        let (scope_status, missing_capabilities) = match status {
            GitHubRecordedScopeStatus::Satisfied => (GitHubScopeStatus::Satisfied, Vec::new()),
            GitHubRecordedScopeStatus::Insufficient => {
                (GitHubScopeStatus::Insufficient, vec![operation])
            }
            GitHubRecordedScopeStatus::Unavailable => (GitHubScopeStatus::Unknown, Vec::new()),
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
