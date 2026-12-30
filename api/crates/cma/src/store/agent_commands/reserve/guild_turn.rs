//! Query the retained Guild authority in the reservation's transaction.

use cma_core_store::command_guild_turn::{read, rules::Lookup};
use layer2_core::sandbox::{agent_io::AgentCommand, Agent};
use mongodb::ClientSession;

use crate::store::sandbox_mongo::MongoSandboxStore;

// formal: core — Check whether steering would add input to the retained Guild turn. | command_guild_turn::rules::running_turn
pub(in crate::store::agent_commands) async fn steers_guild_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
    command: &AgentCommand,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    let lookup = if matches!(command, AgentCommand::Steer { .. }) {
        Lookup::Steer
    } else {
        Lookup::OtherCommand
    };
    Ok(read(
        &store.agent_commands,
        agent.id.as_str(),
        agent.conversation.active_turn,
        lookup,
        session,
    )
    .await?
    .is_some())
}

// formal: core — Inspect any running turn with the original signed bounds. | command_guild_turn::rules::running_turn
pub(in crate::store) async fn guild_turn(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<String>> {
    read(
        &store.agent_commands,
        agent.id.as_str(),
        agent.conversation.active_turn,
        Lookup::Inspect,
        session,
    )
    .await
}
