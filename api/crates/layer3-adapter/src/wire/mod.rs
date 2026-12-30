//! Shared runtime control wire types.
//!
//! Layer 4 consumes these shapes. This crate defines and serializes them,
//! while the supervisor owns filesystem and process behavior.

#[cfg(test)]
use serde::Serialize;

pub use cma_runtime_wire::wire::{
    AgentRef, AgentStartupAccessTool, FencedRequest, WireFailure, WireOperation,
    AGENT_COMPUTER_STATUS_MEDIA_TYPE, AGENT_PROCESS_RESTART_STATUS_MEDIA_TYPE,
    AGENT_RESOURCES_STATUS_MEDIA_TYPE, AGENT_SKILL_UPGRADE_STATUS_MEDIA_TYPE,
    GITHUB_CREDENTIAL_ROUTE_STATUS_MEDIA_TYPE, GITHUB_REPOSITORY_SCOPE_STATUS_MEDIA_TYPE,
};

pub use cma_runtime_wire::wire::{FencedReceipt, RequestFrame, ResponseFrame};

#[cfg(test)]
#[path = "../wire_tests.rs"]
mod tests;

pub mod v4;
