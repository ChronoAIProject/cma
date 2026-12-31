//! Inventory reads through one caller-selected owner credential.

use futures_util::{future::BoxFuture, StreamExt as _};
use tokio::time::Instant;

use super::{
    choices_rules::{
        github_account_observation_allowed, github_choice_admission, github_choice_matches,
        github_choice_source, github_inventory_state, GitHubChoiceAdmission, GitHubChoiceSource,
    },
    inventory::{github_default_binding, GitHubDefaultBinding, GitHubProviderDetail},
    inventory_rules::github_catalog_index,
    valid_browser_id, GitHubAccount, NyxidTransport,
};
use crate::nyxid::protocol::UserServiceCredentialSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubInventoryError {
    LimitExceeded,
    Unavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GitHubInventoryBinding {
    Exact(String),
    Missing,
    Unverified,
}

pub struct GitHubInventoryConnection {
    pub detail: GitHubProviderDetail,
    pub source: GitHubChoiceSource,
    pub account: Option<GitHubAccount>,
}

pub struct GitHubInventory {
    pub binding: GitHubInventoryBinding,
    pub connections: Vec<GitHubInventoryConnection>,
}

impl NyxidTransport<'_> {
    // formal: blocked — Read each owner-visible choice with bounded concurrency | reqwest and futures_util::StreamExt::buffered | choices_rules proves admission, scope of eligible rows and account read guards | github_inventory_checks_choices_before_any_detail_read
    pub async fn github_inventory(
        &self,
        credential: &str,
        service_slug: &str,
        deadline: Instant,
        observe_accounts: bool,
    ) -> Result<GitHubInventory, GitHubInventoryError> {
        let (catalog_id, rows) = self
            .github_source(credential, service_slug, deadline)
            .await
            .map_err(|_| GitHubInventoryError::Unavailable)?;
        let binding = match github_default_binding(service_slug, &catalog_id, &rows) {
            GitHubDefaultBinding::Exact(id) => GitHubInventoryBinding::Exact(id.to_owned()),
            GitHubDefaultBinding::Missing => GitHubInventoryBinding::Missing,
            GitHubDefaultBinding::Unverified => GitHubInventoryBinding::Unverified,
        };
        let choices: Vec<_> = rows
            .iter()
            .filter(|row| {
                github_choice_matches(
                    &catalog_id,
                    row.catalog_service_id.as_deref(),
                    row.is_allowed(),
                )
            })
            .collect();
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        let admissions: Vec<_> = choices
            .iter()
            .take(12)
            .map(|row| valid_browser_id(&row.id) && github_catalog_index(&row.id, &ids).is_some())
            .collect();
        match github_choice_admission(choices.len(), &admissions) {
            GitHubChoiceAdmission::LimitExceeded => {
                return Err(GitHubInventoryError::LimitExceeded)
            }
            GitHubChoiceAdmission::Unavailable => return Err(GitHubInventoryError::Unavailable),
            GitHubChoiceAdmission::Read => {}
        }

        let catalog_valid = valid_browser_id(&catalog_id);
        let catalog_id = &catalog_id;
        let mut probes: Vec<
            BoxFuture<'_, Result<GitHubInventoryConnection, super::ServiceConnectionError>>,
        > = Vec::with_capacity(choices.len());
        for row in choices {
            probes.push(Box::pin(async move {
                let mut detail = self
                    .github_detail(credential, &row.id, &row.slug, catalog_id, deadline)
                    .await?;
                detail.state = github_inventory_state(row.is_active, detail.state);
                let source = github_choice_source(
                    matches!(
                        row.credential_source,
                        Some(UserServiceCredentialSource::Personal)
                    ),
                    matches!(
                        row.credential_source,
                        Some(UserServiceCredentialSource::Org { allowed: true })
                    ),
                );
                let account = if github_account_observation_allowed(
                    observe_accounts,
                    catalog_valid,
                    detail.state,
                ) {
                    self.github_account(credential, catalog_id, &row.id, deadline)
                        .await
                } else {
                    None
                };
                Ok::<_, super::ServiceConnectionError>(GitHubInventoryConnection {
                    detail,
                    source,
                    account,
                })
            }));
        }
        let mut connections = futures_util::stream::iter(probes)
            .buffered(4)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| GitHubInventoryError::Unavailable)?;
        connections.sort_by(|a, b| a.detail.id.cmp(&b.detail.id));
        Ok(GitHubInventory {
            binding,
            connections,
        })
    }
}
