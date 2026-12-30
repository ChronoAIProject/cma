use cma_types::ServiceId;
use serde::{Deserialize, Serialize};

/// An owner-selected connection for one service in a Sandbox scope revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConnectionSelection {
    pub service: ServiceId,
    pub connection_id: String,
}

impl ServiceConnectionSelection {
    pub fn matches_scope(&self, services: &[ServiceId]) -> bool {
        services.contains(&self.service)
            && !self.connection_id.is_empty()
            && self.connection_id.len() <= 128
            && self
                .connection_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    }
}

/// Non-secret evidence for one sandbox credential. For supplied credentials the
/// key id is a hash receipt, state version is one and expiry is unknown (empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCredentialAuthority {
    pub generation: u64,
    pub provider_key_id: String,
    pub provider_state_version: i64,
    pub issued_at: String,
    pub expires_at: String,
    pub grant_fingerprint: String,
}
