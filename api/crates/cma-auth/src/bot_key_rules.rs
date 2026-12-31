//! Policy for documented provider credential ownership on Bot key issuance.

use cma_types::resource_access::ResourceOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bot_key_rules_spec.rs");

// NyxID crates/nyxid-api/src/wire.rs CredentialSourceResponse defines personal, org, org_id and allowed.
// Rule — A Bot key uses a personal service for a person, or an enabled service of the same organization.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures provider_bot_owner_rule(owner, kind, organization, allowed, matches),
))]
pub fn provider_bot_owner_matches(
    owner: &ResourceOwner,
    kind: Option<&str>,
    organization: Option<&str>,
    allowed: Option<bool>,
) -> bool {
    match owner {
        ResourceOwner::Person { .. } => kind == Some("personal"),
        ResourceOwner::Organization { subject } => {
            kind == Some("org") && organization == Some(subject.as_str()) && allowed != Some(false)
        }
    }
}
