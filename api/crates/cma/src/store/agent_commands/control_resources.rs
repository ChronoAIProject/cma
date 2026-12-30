use cma_core_store::command_control_resources::{self as core, Collections, ReadError};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::{
    agent_io::{CommandLedgerError, TargetedControlReservation},
    Agent, Sandbox,
};
use mongodb::{bson::Document, ClientSession};

use super::ApplyError;
use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};

pub(super) use core::TargetRows;

pub(super) async fn read(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    target: Option<&TargetedControlReservation>,
    session: &mut ClientSession,
) -> Result<(Document, Agent, Sandbox, Option<Document>, TargetRows), ApplyError> {
    core::read(
        Collections {
            agents: &store.agents,
            sandboxes: store.sandboxes.name(),
            policies: store.resource_policies.name(),
            commands: store.agent_commands.name(),
        },
        agent_id.as_str(),
        target,
        session,
        |row| read_agent(row).map_err(|_| CommandLedgerError::Corrupt),
        |row| read_sandbox(row).map_err(|_| CommandLedgerError::Corrupt),
    )
    .await
    .map_err(|error| match error {
        ReadError::Ledger(error) => ApplyError::Domain(error),
        ReadError::Driver(error) => ApplyError::Driver(error),
    })
}
