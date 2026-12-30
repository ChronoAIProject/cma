//! Exact selected connection, repository and provider-key material qualification.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_material_rules_spec.rs");

// Rule — A selected GitHub connection names the GitHub service and exact admitted service ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_connection_matches_rule(service, admitted, route, result)))]
pub fn github_connection_matches(service: &str, admitted: &str, route: &str) -> bool {
    service == "api-github" && admitted == route
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepositoryBinding<'a> {
    pub repository: &'a str,
    pub public: bool,
}

// Rule — A route carries exactly the originally selected repository and scope requirement, or neither side has a repository.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_scope_matches_rule(admitted, route, result)))]
pub fn repository_scope_matches(
    admitted: Option<RepositoryBinding<'_>>,
    route: Option<RepositoryBinding<'_>>,
) -> bool {
    match (admitted, route) {
        (None, None) => true,
        (Some(admitted), Some(route)) => {
            admitted.repository == route.repository && admitted.public == route.public
        }
        _ => false,
    }
}

// Rule — No route is permitted for a supplied credential; a managed route must qualify through its existing validator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_route_allowed_rule(managed, route_valid, result)))]
pub fn credential_route_allowed(managed: bool, route_valid: Option<bool>) -> bool {
    match route_valid {
        None => true,
        Some(valid) => managed && valid,
    }
}

// Rule — Material belongs to the exact persisted provider-key digest, using the original hash implementation as the supplied observed fact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures material_digest_matches_rule(expected, observed, result)))]
pub fn material_digest_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}
