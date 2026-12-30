//! Authenticated receiver messages. External handles are adapter assertions;
//! the receiver separately checks its locally assigned Sandbox and boot.
pub(crate) use cma_runtime_wire::desktop_ownership::wire::desktop_refusal_state;
pub use cma_runtime_wire::desktop_ownership::wire::{
    is_failed_desktop_header, DESKTOP_OWNER_HEADER, DESKTOP_RECEIVER_LEASE_MS,
    DESKTOP_STATE_FAILED, DESKTOP_STATE_HEADER, DESKTOP_STATE_STARTING,
};

pub use cma_runtime_wire::desktop_ownership::wire::{
    DesktopAcknowledgement, DesktopChallengeRequest, DesktopConfirmation,
};
