use crate::credential_material_rules::{issuance_generation_allowed, CredentialSourceIdentity};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateCredentialRoute {
    Read(u64),
    Mint(u64),
    Refuse,
}

// Rule — Read the original supplied generation. Mint generation one only for a managed source with no issued or pending generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_create_route_rule(source, pending, committed, result)))]
pub fn credential_create_route(
    source: CredentialSourceIdentity<'_>,
    pending: Option<u64>,
    committed: u64,
) -> CreateCredentialRoute {
    match source {
        CredentialSourceIdentity::Provided { .. } | CredentialSourceIdentity::Binding { .. } => {
            CreateCredentialRoute::Read(committed)
        }
        CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. } => {
            if issuance_generation_allowed(pending, committed, 1) {
                CreateCredentialRoute::Mint(1)
            } else {
                CreateCredentialRoute::Refuse
            }
        }
    }
}
