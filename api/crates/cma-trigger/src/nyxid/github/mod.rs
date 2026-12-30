//! Credential-supplied GitHub observations from the NyxID provider.

mod account;
pub mod choices;
pub mod choices_rules;
pub mod inventory;
pub mod inventory_rules;
pub mod recorded_scope;
pub mod recorded_scope_rules;
pub mod repository;
pub mod repository_rules;
pub mod rules;
pub mod verification;
pub mod verification_rules;
pub use account::GitHubAccount;

use reqwest::header::HeaderMap;
use reqwest::Response;
use tokio::time::Instant;

use super::{protocol::malformed, unavailable, NyxidTransport, ServiceConnectionError};
use rules::{github_header_text, github_scope_set_valid, github_token_valid, GitHubTokenKind};

impl NyxidTransport<'_> {
    pub async fn github_user(
        &self,
        credential: &str,
        catalog_id: &str,
        connection_id: &str,
        deadline: Instant,
    ) -> Result<Response, ServiceConnectionError> {
        self.send(
            self.http
                .get(self.endpoint(&format!("/api/v1/proxy/{catalog_id}/user")))
                .query(&[("_nyxid_via", connection_id)])
                .bearer_auth(credential),
            true,
            Some(deadline),
        )
        .await
    }
}

/// Interpret a single live scope observation. Duplicate or unparseable headers
/// are unavailable; an invalid scope spelling or oversized list is malformed.
// formal: blocked — Read the exact provider header and split/trim its comma-separated values | reqwest::header::HeaderMap and str::split | rules::github_header_text and rules::github_scope_set_valid prove singleton and token bounds | github_scope_header_preserves_typed_refusals
pub fn observed_oauth_scopes(headers: &HeaderMap) -> Result<Vec<&str>, ServiceConnectionError> {
    let observed: Vec<_> = headers
        .get_all("x-oauth-scopes")
        .iter()
        .take(2)
        .map(|value| value.to_str().ok())
        .collect();
    let header = github_header_text(&observed)
        .ok_or_else(|| unavailable("selected GitHub credential scope was not observed"))?;
    let characters: Vec<_> = header.chars().collect();
    if characters.is_empty() || !crate::rules::launch_nonblank(&characters) {
        return Ok(Vec::new());
    }
    let scopes: Vec<_> = header.split(',').take(101).map(str::trim).collect();
    let bytes: Vec<_> = scopes.iter().map(|scope| scope.as_bytes()).collect();
    if !github_scope_set_valid(&bytes) {
        return Err(malformed());
    }
    Ok(scopes)
}

pub fn valid_git_scope(scope: &str) -> bool {
    github_token_valid(scope.as_bytes(), GitHubTokenKind::Scope)
}

pub fn valid_browser_id(id: &str) -> bool {
    github_token_valid(id.as_bytes(), GitHubTokenKind::BrowserId)
}

// formal: blocked — Split the repository HTTPS path and strip the exact suffix | str::strip_prefix, str::trim_end_matches and str::split_once | rules::github_token_valid proves component syntax | github_provider_tokens_pin_path_and_scope_grammar
pub fn repository_path(raw: &str) -> Option<[&str; 2]> {
    let path = raw
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/');
    let (namespace, name) = path.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    [namespace, name]
        .iter()
        .all(|part| github_token_valid(part.as_bytes(), GitHubTokenKind::RepositoryComponent))
        .then_some([namespace, name])
}
