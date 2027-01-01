//! Decide what a published Revive does with the commands of one Agent.

use cma_sandbox_domain::status::AgentStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_command_settlement_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevivedAgentCommands {
    Runnable,
    Unavailable,
    Refused,
}

/// Rule — A Revive publishes an Agent as ready or failed. Any other status refuses the publication.
#[cfg_attr(verus_keep_ghost, verus_spec(commands => ensures revived_agent_commands_rule(status, commands)))]
pub fn revived_agent_commands(status: AgentStatus) -> RevivedAgentCommands {
    match status {
        AgentStatus::Ready => RevivedAgentCommands::Runnable,
        AgentStatus::Failed => RevivedAgentCommands::Unavailable,
        _ => RevivedAgentCommands::Refused,
    }
}
