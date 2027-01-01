//! Provider-neutral values shared by sandbox adapters and their callers.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

use cma_runtime_wire::{
    agent::{PermissionLevel, ReasoningEffort},
    wire,
};

pub mod agent_sandbox {
    pub mod model_pod_binding;
    #[cfg(test)]
    pub(crate) use model_pod_binding::PodBinding;
}
pub mod adapter;
pub use adapter::{RetainedAgentSettings, RetainedChoiceRestore};
pub mod agent_provider;
pub mod assigned_home;
pub mod binding_diagnostics;
pub mod browser;
pub mod capacity_recovery;
#[cfg(test)]
mod allocation_probe;

pub mod codex {
    pub mod connections;
    pub mod deliverable_output;
}
pub mod conversation;
pub mod conversation_channel;
pub mod conversation_delivery_rules;
pub mod prompt_permission;
pub mod conversation_output;
use conversation::ConversationInput;
use conversation_observation::{ConversationMetadata, ConversationUsage};
pub use conversation_output::ConversationUpdate;
use cma_runtime_wire::prompt_identity::PromptIdentity;
use error::{AdapterError, Result};
#[cfg(test)]
use error::RuntimeContractMismatch;
pub mod runtime_output;
pub mod runtime_output_ack_error;
pub mod runtime_output_rules;
pub mod runtime_output_update;
pub mod terminal_observation;
pub use runtime_output::{RuntimeOutputReceipt, RuntimeOutputSource};
pub use runtime_output_update::RuntimeOutputUpdate;
pub mod conversation_observation;
pub mod create_allocation;
pub mod error;
pub mod file_read_diagnostics;
pub mod file_receiver_retry;
pub mod file_receiver_retry_rules;
pub mod home_finality;
pub mod home_receipt;
pub mod home_snapshot_job;
pub mod hosted {
    pub mod checkpoint_store;
}
pub mod inspection_admission;
pub mod inspection_admission_rules;
pub mod inventory_cursor;
pub mod home_inventory;
pub mod home_routing;
pub mod home_snapshot;
pub mod home_snapshot_view;
pub mod home_volume;
pub mod ingress_budget;
pub mod native_authority;
pub mod native_pool;
pub mod owner_protocol;
pub mod owner_control;
pub mod owner_control_rules;
pub mod provider_finality;
pub mod provider_selection;
pub mod receiver_failure;
pub mod recovery_diagnostics;
pub mod reopen_diagnostics;
pub mod receiver_settlement;
pub mod released_runtime;
pub mod released_runtime_rules;
pub mod resource_execution_control;
pub mod revive_receiver;
pub mod runtime;
pub mod runtime_recovery;
pub mod runtime_request_audit;
pub mod runtime_retirement;
pub mod runtime_startup;
pub mod runtime_startup_policy;
pub mod sandbox_metrics;
pub mod stale_turn;
pub mod tool_diff;
pub mod warm_pool_qualification;
pub mod workspace_prepare_observation;
pub mod workspace_removal;

/// Frames carried by the authenticated desktop WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopFrame {
    Binary(Vec<u8>),
    Text(String),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close,
}

pub mod desktop_ownership;
pub use desktop_ownership::{DesktopConnection, DesktopConnectionHandle};
