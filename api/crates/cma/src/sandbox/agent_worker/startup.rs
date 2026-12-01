//! Attachment utilities for recovering an already published conversation.
use layer2_core::sandbox::Agent;
use layer3_adapter::{AgentOpenRequest, ConversationChannel};
use tokio::sync::mpsc;

use super::startup_support::{
    initial_open_request, registry_failure, valid_conversation_id, UPDATE_BUFFER,
};
use super::support::{
    adapter_failure, runtime_capabilities, runtime_options, AgentContext, WorkerFailure,
};
use super::AgentWorker;
use crate::sandbox::live_agents::{LiveAgentAttachment, LiveAgentTarget};

#[path = "startup_attachment.rs"]
mod attachment;
pub(super) use attachment::validated_open_request;
