//! Definitions that move to `cma-operation-runner`.

use super::*;

#[derive(Debug, serde::Deserialize)]
pub(crate) struct ActiveCredentialReceiverGrant {
    pub(crate) owner_epoch: u64,
    pub(crate) write_fence: u64,
    pub(crate) server_now_ms: i64,
    pub(crate) expires_at_ms: i64,
}
