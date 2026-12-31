use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

use super::{observed_oauth_scopes, rules::github_account_valid, NyxidTransport};
use crate::nyxid::response::decode;

#[derive(Serialize)]
pub struct GitHubAccount {
    pub login: String,
    pub observed_scopes: Option<Vec<String>>,
    #[serde(skip)]
    pub id: u64,
}

#[derive(Deserialize)]
struct GitHubUser {
    id: u64,
    login: String,
}

impl NyxidTransport<'_> {
    pub async fn github_account(
        &self,
        credential: &str,
        catalog_id: &str,
        connection_id: &str,
        deadline: Instant,
    ) -> Option<GitHubAccount> {
        // The owner can still see the inventory when the optional GitHub read
        // fails. A single provider deadline bounds the entire report.
        let deadline = deadline.min(Instant::now() + Duration::from_secs(1));
        timeout_at(deadline, async {
            let response = self
                .github_user(credential, catalog_id, connection_id, deadline)
                .await
                .ok()?;
            let observed_scopes = observed_oauth_scopes(response.headers())
                .ok()
                .map(|scopes| scopes.into_iter().map(str::to_owned).collect());
            let user: GitHubUser = decode(response).await.ok()?;
            github_account_valid(user.id, user.login.as_bytes()).then_some(GitHubAccount {
                id: user.id,
                login: user.login,
                observed_scopes,
            })
        })
        .await
        .ok()
        .flatten()
    }
}
