//! Credential-scoped repository observations through the NyxID provider.

use serde::Deserialize;
use tokio::time::Instant;

use super::{
    observed_oauth_scopes, repository_path, valid_browser_id, valid_git_scope, NyxidTransport,
    ServiceConnectionError,
};
use super::{
    repository_rules::{
        github_commit_evidence_valid, github_recorded_scope_allowed, github_reference,
        github_repository_usable, github_scope_agreement,
    },
    rules::{github_accepted_scopes, github_scope_intersection},
};
use crate::nyxid::{protocol::malformed, response::decode};

#[derive(Deserialize)]
struct Repository {
    full_name: String,
    default_branch: String,
    private: bool,
    disabled: bool,
    archived: bool,
    permissions: Option<RepositoryPermissions>,
}

#[derive(Deserialize)]
struct RepositoryPermissions {
    push: bool,
}

#[derive(Deserialize)]
struct Commit {
    sha: String,
}

pub struct GitHubScopeObservation<'a> {
    pub connection_id: &'a str,
    pub active_oauth: bool,
    pub scopes: Option<&'a [String]>,
}

pub struct GitHubRepositoryRequest<'a> {
    pub url: &'a str,
    pub reference: Option<&'a str>,
    pub pinned_commit: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GitHubRepositoryEvidence {
    Verified { commit: String, repository: String },
    InsufficientScope,
    RepositoryUnavailable,
    ReferenceUnavailable,
}

impl NyxidTransport<'_> {
    // formal: blocked — Corroborate a recorded scope with the provider read | reqwest and HeaderMap | repository_rules::github_recorded_scope_allowed and github_scope_agreement decide exact evidence; rules::github_scope_intersection checks observations | github_live_scope_refuses_mismatch_before_repository_reads
    pub async fn github_live_scope(
        &self,
        credential: &str,
        catalog_id: &str,
        observation: GitHubScopeObservation<'_>,
        public_write: bool,
        deadline: Instant,
    ) -> Result<bool, ServiceConnectionError> {
        let recorded = observation
            .scopes
            .filter(|scopes| {
                github_recorded_scope_allowed(
                    observation.active_oauth,
                    valid_browser_id(catalog_id),
                    scopes.iter().all(|scope| valid_git_scope(scope)),
                )
            })
            .ok_or_else(malformed)?;
        let live = self
            .github_user(credential, catalog_id, observation.connection_id, deadline)
            .await?;
        let accepted = github_accepted_scopes(public_write);
        let live_scopes = observed_oauth_scopes(live.headers())?;
        let recorded_scopes: Vec<_> = recorded.iter().map(String::as_str).collect();
        github_scope_agreement(
            github_scope_intersection(accepted, &recorded_scopes),
            github_scope_intersection(accepted, &live_scopes),
        )
        .ok_or_else(malformed)
    }

    // formal: blocked — Fetch repository and reference evidence with exact scoped URLs | reqwest, Url::path_segments_mut and serde_json via response::decode | repository_rules verifies usability, reference precedence and commit shape/match | github_repository_read_checks_metadata_before_reference
    pub async fn github_repository_evidence(
        &self,
        credential: &str,
        catalog_id: &str,
        observation: GitHubScopeObservation<'_>,
        public_write: bool,
        request: GitHubRepositoryRequest<'_>,
        deadline: Instant,
    ) -> Result<GitHubRepositoryEvidence, ServiceConnectionError> {
        let connection_id = observation.connection_id;
        if !self
            .github_live_scope(credential, catalog_id, observation, public_write, deadline)
            .await?
        {
            return Ok(GitHubRepositoryEvidence::InsufficientScope);
        }
        let [namespace, name] = repository_path(request.url).ok_or_else(malformed)?;
        let get = |path: reqwest::Url| {
            self.send(
                self.http
                    .get(path)
                    .query(&[("_nyxid_via", connection_id)])
                    .bearer_auth(credential)
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28"),
                true,
                Some(deadline),
            )
        };
        let mut url =
            reqwest::Url::parse(&self.endpoint(&format!("/api/v1/proxy/{catalog_id}/repos")))
                .map_err(|_| malformed())?;
        url.path_segments_mut()
            .map_err(|_| malformed())?
            .extend([namespace, name]);
        let accepted = github_accepted_scopes(public_write);
        let metadata: Repository = match get(url.clone()).await {
            Ok(response) if response_has_scope(response.headers(), accepted) => {
                decode(response).await?
            }
            Ok(_) => return Err(malformed()),
            Err(ServiceConnectionError::NotFound | ServiceConnectionError::Refused) => {
                return Ok(GitHubRepositoryEvidence::RepositoryUnavailable);
            }
            Err(error) => return Err(error),
        };
        let repository = format!("{namespace}/{name}");
        if !github_repository_usable(
            public_write,
            metadata.full_name.eq_ignore_ascii_case(&repository),
            metadata.disabled,
            metadata.private,
            metadata.archived,
            metadata.permissions.is_some_and(|value| value.push),
        ) {
            return Ok(GitHubRepositoryEvidence::RepositoryUnavailable);
        }
        let reference = github_reference(
            request.pinned_commit,
            request.reference,
            &metadata.default_branch,
        )
        .ok_or_else(malformed)?;
        url.path_segments_mut()
            .map_err(|_| malformed())?
            .extend(["commits", reference]);
        let commit: Commit = match get(url).await {
            Ok(response) if response_has_scope(response.headers(), accepted) => {
                decode(response).await?
            }
            Ok(_) => return Err(malformed()),
            Err(ServiceConnectionError::NotFound | ServiceConnectionError::Refused) => {
                return Ok(GitHubRepositoryEvidence::ReferenceUnavailable);
            }
            Err(error) => return Err(error),
        };
        let exact_pin = request
            .pinned_commit
            .is_none_or(|pin| commit.sha.eq_ignore_ascii_case(pin));
        if !github_commit_evidence_valid(commit.sha.as_bytes(), exact_pin) {
            return Err(malformed());
        }
        Ok(GitHubRepositoryEvidence::Verified {
            commit: commit.sha.to_ascii_lowercase(),
            repository,
        })
    }
}

fn response_has_scope(headers: &reqwest::header::HeaderMap, accepted: &[&str]) -> bool {
    observed_oauth_scopes(headers).is_ok_and(|scopes| github_scope_intersection(accepted, &scopes))
}
