#[cfg(verus_keep_ghost)]
include!("agent_io_spec.rs");

mod admission;
mod command;
mod external_event;
mod input;
mod interaction_command;
mod interaction_input;

pub use admission::{
    AgentAuthorizationRevision, AgentCommandSource, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX,
};
pub use command::AgentInputOrder;
pub use external_event::{external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES};
pub use input::{AgentAttachmentReference, AgentContent};

#[cfg(test)]
mod event_tests;

pub use interaction_command::AgentCommand;
pub use interaction_input::AgentInput;
