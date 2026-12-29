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
