//! The kernel-neutral sandbox adapter contract.
use crate::desktop_ownership::{challenge, open, DesktopOwnedRuntime};
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner,
};
use crate::stale_turn::StaleTurnProducer;
use tokio::sync::mpsc;
mod contract;
mod refusals;
mod runtime_inspection;
mod runtime_provision;
mod validation;
use crate::{
    wire::v4, AdapterCapabilities, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationUpdate, ResourceReading, Result, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeObservation, RuntimeProvisionRequest, RuntimeTransitionAction, RuntimeTransitionPermit,
    SandboxSpec,
};
use validation::{require_admitted_context, unsupported};

pub use contract::SandboxAdapter;
