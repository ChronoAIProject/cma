use super::*;
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner,
};
use crate::wire::v4;
use crate::{
    desktop_ownership::DesktopOwnedRuntime, stale_turn::StaleTurnProducer, Result,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[path = "adapter_sandbox/implementation.rs"]
mod implementation;
