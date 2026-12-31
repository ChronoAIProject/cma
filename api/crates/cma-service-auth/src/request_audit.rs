//! Bounded Gateway-to-Manager HTTP audit protocol.
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("request_audit_spec.rs");

pub const PATH: &str = "/api/v1/cmaeg/request-audit";
/// Retained spelling for callers of the audit protocol. The receiver owns grant enforcement.
pub const WRITE_PERMISSION: &str = "cma:gateway:audit:write";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum Event {
    Reserve {
        request_id: String,
        method: String,
        route: String,
    },
    Bind {
        request_id: String,
        identity: Identity,
    },
    Finish {
        request_id: String,
        status: u16,
    },
}

impl Event {
    /// Rule — An audit event borrows its own complete request ID at every stage.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_request_id_rule(self, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn request_id(&self) -> &str {
        match self {
            Self::Reserve { request_id, .. }
            | Self::Bind { request_id, .. }
            | Self::Finish { request_id, .. } => request_id,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Identity {
    pub subject: String,
    pub scope: Scope,
    pub organization: Option<String>,
    pub credential: Credential,
    pub client: Client,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Scope {
    Personal,
    Organization,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Credential {
    WebSession,
    Bearer,
    OwnerKey,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Client {
    Web,
    Api,
    Cli,
    Sdk,
}
