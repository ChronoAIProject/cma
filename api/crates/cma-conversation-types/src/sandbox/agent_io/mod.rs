#[cfg(verus_keep_ghost)]
include!("agent_io_spec.rs");

mod admission;
mod command;
mod external_event;
mod input;

pub use admission::{
    first_message_origin, AgentAuthorizationRevision, AgentCommandSource, AgentResponseStatus, AgentSourceKind,
    GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX,
};
pub use command::AgentInputOrder;
pub use external_event::{external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES};
pub use input::{AgentAttachmentReference, AgentContent};

#[cfg(test)]
mod event_tests;
