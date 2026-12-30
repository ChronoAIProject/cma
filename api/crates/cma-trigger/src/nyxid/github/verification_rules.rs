//! Connection precedence and compatibility scope admission for live GitHub verification.

use super::rules::{github_scope_intersection, github_token_valid, GitHubTokenKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("verification_rules_spec.rs");

// Rule — A retained selection has priority over the requested ID, even when
// it is malformed. Absence of both is the only case eligible for a default.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_verification_connection_result(retained,requested,result)))]
pub fn github_verification_connection<'a>(
    retained: Option<&'a str>,
    requested: Option<&'a str>,
) -> Option<&'a str> {
    match retained {
        Some(id) => Some(id),
        None => requested,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubVerificationScope {
    Read,
    PublicWrite,
    Refused,
}

// Rule — An explicit operation chooses its live scope. A compatibility token
// without an explicit operation requires a valid catalog, an active OAuth row
// and a recorded exact repo scope before corroborating private-read authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_verification_scope_result(public_write,catalog_id,active,scopes,result)))]
pub fn github_verification_scope(
    public_write: Option<bool>,
    catalog_id: &[u8],
    active: bool,
    scopes: &[&str],
) -> GitHubVerificationScope {
    match public_write {
        Some(true) => GitHubVerificationScope::PublicWrite,
        Some(false) => GitHubVerificationScope::Read,
        None if github_token_valid(catalog_id, GitHubTokenKind::BrowserId)
            && active
            && github_scope_intersection(&["repo"], scopes) =>
        {
            GitHubVerificationScope::Read
        }
        None => GitHubVerificationScope::Refused,
    }
}
