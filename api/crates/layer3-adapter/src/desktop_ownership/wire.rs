//! Authenticated receiver messages. External handles are adapter assertions;
//! the receiver separately checks its locally assigned Sandbox and boot.
use super::DesktopOwnership;
use serde::{Deserialize, Serialize};

pub(crate) use cma_runtime_wire::desktop_ownership::wire::desktop_refusal_state;
pub use cma_runtime_wire::desktop_ownership::wire::{
    is_failed_desktop_header, DESKTOP_OWNER_HEADER, DESKTOP_RECEIVER_LEASE_MS,
    DESKTOP_STATE_FAILED, DESKTOP_STATE_HEADER, DESKTOP_STATE_STARTING,
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopChallengeRequest {
    pub sandbox_id: String,
    pub runtime_id: String,
    /// None starts one new connection; Some renews this exact live session.
    pub previous: Option<DesktopOwnership>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopConfirmation {
    pub ownership: DesktopOwnership,
    pub nonce: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopAcknowledgement {
    pub ownership: DesktopOwnership,
}
