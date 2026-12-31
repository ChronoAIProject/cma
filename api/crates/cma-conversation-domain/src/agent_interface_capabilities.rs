use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_interface_capabilities_spec.rs");

/// A projection of demonstrated core operations, further constrained by each
/// public interface. Busy messages use the durable command queue; live deltas
/// remain distinct from replayable committed message events.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentInterfaceCapabilities {
    pub schema_versions: Vec<u16>,
    pub text_input: bool,
    pub attachment_input: bool,
    pub tool_events: bool,
    pub approval_control: bool,
    pub steer: bool,
    pub interrupt: bool,
    pub durable_event_replay: bool,
    pub durable_text_deltas: bool,
    pub busy_message_queue: bool,
}

/// Observe the grants that the public Agent interface reports.
pub trait AgentInterfaceCapabilitySource {
    const SCHEMA_VERSION: u16;

    fn conversation(&self) -> bool;
    fn steer(&self) -> bool;
    fn interrupt(&self) -> bool;
}

impl AgentInterfaceCapabilities {
    // formal: core — Apply the checked projection to the runtime's observed grants. | agent_interface_capabilities::project_agent_interface_capabilities
    pub fn from_runtime<R: AgentInterfaceCapabilitySource>(runtime: &R) -> Self {
        let conversation = runtime.conversation();
        let steer = runtime.steer();
        let interrupt = runtime.interrupt();
        project_agent_interface_capabilities(R::SCHEMA_VERSION, conversation, steer, interrupt)
    }
}

// Rule — Report the supplied schema version and gate Agent interaction on Conversation and the specific control capability.
// Use Vec construction and push to expose the singleton list to Verus.
#[allow(clippy::vec_init_then_push)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_interface_capabilities_rule(schema_version, conversation, steer, interrupt, result)))]
pub fn project_agent_interface_capabilities(
    schema_version: u16,
    conversation: bool,
    steer: bool,
    interrupt: bool,
) -> AgentInterfaceCapabilities {
    let mut schema_versions = Vec::with_capacity(1);
    schema_versions.push(schema_version);
    AgentInterfaceCapabilities {
        schema_versions,
        text_input: conversation,
        attachment_input: false,
        tool_events: conversation,
        approval_control: conversation,
        steer: conversation && steer,
        interrupt: conversation && interrupt,
        durable_event_replay: true,
        durable_text_deltas: false,
        busy_message_queue: conversation,
    }
}
