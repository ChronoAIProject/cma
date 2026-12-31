#[cfg(verus_keep_ghost)]
include!("agent_io_spec.rs");

mod admission;
mod admission_metadata;
mod admission_selectors;
mod command;
mod command_authority;
mod external_event;
mod first_message;
mod input;
mod interaction_admission;
mod interaction_command;
mod interaction_continuation;
mod interaction_event;
mod interaction_input;

pub use admission::{
    AgentAuthorizationRevision, AgentCommandSource, AgentResponseStatus, AgentSourceKind,
};
pub use command::AgentInputOrder;
pub use command_authority::{GUILD_LAUNCH_AUTHORITY_PREFIX, STARTUP_COMMAND_AUTHORITY_PREFIX};
pub use external_event::{external_event_key, ExternalEventContext, MAX_EXTERNAL_EVENT_BYTES};
pub use first_message::is_first_message;
pub use input::{AgentAttachmentReference, AgentContent};
pub use interaction_admission::{AdmissionReceipt, AgentActor, AgentCommandEnvelope, AgentOwner};
pub use interaction_command::AgentCommand;
pub use interaction_continuation::ExternalEventContinuation;
pub use interaction_input::AgentInput;

#[cfg(test)]
mod event_tests;
