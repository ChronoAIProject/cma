use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("github_repository_scope_spec.rs");

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GithubRepositoryScope {
    pub repository: String,
    pub required_scope: GithubRepositoryScopeNeed,
    pub manage_url: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum GithubRepositoryScopeNeed {
    PublicRepo,
    Repo,
}

impl GithubRepositoryScopeNeed {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_scope_label_rule(self, result)))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PublicRepo => "public_repo",
            Self::Repo => "repo",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == repository_scope_membership_rule(self, scopes@)))]
    pub fn is_satisfied_by(self, scopes: &[&str]) -> bool {
        let public = matches!(self, Self::PublicRepo);
        scopes.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(accepted: bool => ensures accepted == ((*scope)@ == "repo"@ || (public && (*scope)@ == "public_repo"@))))]
            |scope| *scope == "repo" || (public && *scope == "public_repo"),
        )
    }
}

impl GithubRepositoryScope {
    // formal: blocked — Require canonical repository components and the exact management path on a credential-free HTTPS URL. | library conversion | URL parsing and its composition with selector checks are unproved.
    pub(crate) fn is_valid(&self, connection_id: &str) -> bool {
        let valid_repo = self
            .repository
            .split_once('/')
            .is_some_and(|(owner, name)| {
                [owner, name].into_iter().all(|part| {
                    !part.is_empty()
                        && part.len() <= 100
                        && !matches!(part, "." | "..")
                        && part.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                        })
                })
            });
        valid_repo
            && url::Url::parse(&self.manage_url).is_ok_and(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == format!("/keys/{connection_id}")
                    && url.query().is_none()
                    && url.fragment().is_none()
            })
    }
}
