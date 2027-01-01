use cma_types::ServiceId;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// An owner-selected connection for one service in a Sandbox scope revision.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ServiceConnectionSelection {
    pub service: ServiceId,
    pub connection_id: String,
}

impl ServiceConnectionSelection {
    // formal: core — Borrow the selected service and the supplied service IDs through the shared connection_scope_rule.
    pub fn matches_scope(&self, services: &[ServiceId]) -> bool {
        let names = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        crate::connection_scope::connection_matches_scope(
            self.service.as_str(),
            self.connection_id.as_bytes(),
            &names,
        )
    }
}

/// Non-secret evidence for one sandbox credential. For supplied credentials the
/// key id is a hash receipt, state version is one and expiry is unknown (empty).
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxCredentialAuthority {
    pub generation: u64,
    pub provider_key_id: String,
    pub provider_state_version: i64,
    pub issued_at: String,
    pub expires_at: String,
    pub grant_fingerprint: String,
}
