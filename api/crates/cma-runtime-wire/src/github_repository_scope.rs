use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("github_repository_scope_spec.rs");

mod validation;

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
    // formal: core — Require canonical repository components and the exact management path on a credential-free HTTPS URL. | URL boundary | Parse with url::Url and pass its named observed parts to the checked route rule. | github_repository_scope::validation::management_url_fields_valid
    pub(crate) fn is_valid(&self, connection_id: &str) -> bool {
        if !validation::repository_slug_valid(&self.repository) {
            return false;
        }
        let Ok(url) = url::Url::parse(&self.manage_url) else {
            return false;
        };
        validation::management_url_fields_valid(
            validation::ManagementUrl {
                scheme: url.scheme(),
                host: url.host_str(),
                username: url.username(),
                password: url.password(),
                path: url.path(),
                query: url.query(),
                fragment: url.fragment(),
            },
            connection_id,
        )
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GithubRepositoryScope { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GithubRepositoryScope { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GithubRepositoryScopeNeed { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GithubRepositoryScopeNeed { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
