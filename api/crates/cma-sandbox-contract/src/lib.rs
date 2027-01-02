//! Provider-neutral values shared by sandbox adapters and their callers.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

use cma_runtime_wire::{
    agent::{PermissionLevel, ReasoningEffort},
    prompt_identity::PromptIdentity,
    wire,
};

pub mod agent_sandbox {
    pub mod model_pod_binding;
    #[cfg(test)]
    pub(crate) use model_pod_binding::PodBinding;
}
pub mod agent_provider;
pub mod binding_diagnostics;
pub mod codex {
    pub mod connections;
    pub mod deliverable_output;
}
pub mod conversation;
pub mod conversation_observation;
pub mod create_allocation;
pub mod error;
pub mod file_read_diagnostics;
pub mod file_receiver_retry;
pub mod file_receiver_retry_rules;
pub mod home_finality;
pub mod home_receipt;
pub mod home_snapshot_authority;
pub mod home_validation;
pub mod home_snapshot_job;
pub mod ingress_budget;
pub mod native_authority;
pub mod native_network;
pub mod native_pool;
pub mod owner_protocol;
pub mod provider_selection;
pub mod receiver_settlement;
pub mod released_runtime;
pub mod revive_receiver;
pub mod runtime;
pub mod runtime_recovery;
pub mod runtime_request_audit;
pub mod runtime_startup;
pub mod runtime_startup_policy;
pub mod sandbox_metrics;
pub mod tool_diff;
pub mod warm_pool_qualification;
pub mod workspace_prepare_observation;
pub mod workspace_removal;

#[cfg(test)]
use agent_client_protocol_schema::v1::ToolCallUpdateFields;
#[cfg(test)]
use cma_runtime_wire::runtime::RuntimeHandle;

/// Frames carried by the authenticated desktop WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopFrame {
    Binary(Vec<u8>),
    Text(String),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}
