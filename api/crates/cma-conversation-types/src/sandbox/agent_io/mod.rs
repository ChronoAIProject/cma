#[cfg(verus_keep_ghost)]
include!("agent_io_spec.rs");

mod admission;
mod command;
mod command_authority;
mod external_event;
mod first_message;
mod input;
mod interaction_command;
mod interaction_input;

pub use admission::{
    AgentAuthorizationRevision, AgentCommandSource, AgentResponseStatus, AgentSourceKind,
};
pub use command::AgentInputOrder;
pub use command_authority::{GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX};
pub use external_event::{external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES};
pub use first_message::is_first_message;
pub use input::{AgentAttachmentReference, AgentContent};
pub use interaction_command::AgentCommand;
pub use interaction_input::AgentInput;

#[cfg(test)]
mod event_tests;
