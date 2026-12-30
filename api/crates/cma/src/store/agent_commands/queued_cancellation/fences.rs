use layer2_core::sandbox::agent_io::{
    validate_command_reservation_policy, AdmittedAgentCommand, CommandLedgerError,
    QueuedCancellationReservation,
};
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::{bson::Document, ClientSession};

use super::super::ApplyError;
use crate::store::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use cma_core_store::{
    command_reservation_fence::rules::write_matched, queued_cancellation_fence as core,
    targeted_control_fence::rules::ResourceFence,
};

pub(in crate::store::agent_commands) async fn current_with_observation(
    store: &MongoSandboxStore,
    request: &QueuedCancellationReservation,
    session: &mut ClientSession,
    matches: impl FnOnce(&Agent, &Sandbox) -> bool,
) -> Result<Option<(Agent, Sandbox, Document)>, ApplyError> {
    store
        .bindings
        .conversation_authority(request.command.binding.as_ref(), session)
        .await?;
    let (row, agent, parent, policy_row, _) = super::super::control_resources::read(
        store,
        &request.command.envelope.agent_id,
        None,
        session,
    )
    .await?;
    request.validate_current_identity(&agent, &parent)?;
    if !matches(&agent, &parent) {
        return Ok(None);
    }
    let policy = policy_row
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
    Ok(Some((agent, parent, row)))
}

pub(in crate::store::agent_commands) async fn resources(
    store: &MongoSandboxStore,
    agent: &Agent,
    parent: &Sandbox,
    agent_update: Option<Document>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    // The Sandbox retains its own format; adoption must not disable cancellation.
    core::resources(
        session,
        core::Rows {
            agent: agent.id.as_str(),
            agent_revision: agent.revision,
            agent_created_at: &agent.created_at,
            sandbox: parent.id.as_str(),
            sandbox_revision: parent.revision,
            sandbox_created_at: &parent.created_at,
            schema_version: DOCUMENT_SCHEMA_VERSION,
        },
        agent_update,
        |session, resource, filter, update| async move {
            let collection = match resource {
                ResourceFence::Agent => &store.agents,
                ResourceFence::Sandbox => &store.sandboxes,
            };
            let filter = crate::store::work_schema::for_collection(collection, filter);
            let saved = collection
                .update_one(filter, update)
                .session(&mut *session)
                .await?;
            Ok::<_, mongodb::error::Error>((session, saved.matched_count))
        },
    )
    .await
    .map_err(|error| match error {
        core::WriteError::Ledger(error) => ApplyError::Domain(error),
        core::WriteError::Driver(error) => ApplyError::Driver(error),
    })
}

pub(in crate::store::agent_commands) async fn source(
    store: &MongoSandboxStore,
    response: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let (filter, update) = core::source_filter(response, DOCUMENT_SCHEMA_VERSION)?;
    let changed = store
        .agent_commands
        .update_one(filter, update)
        .session(session)
        .await?;
    if !write_matched(changed.matched_count) {
        return Err(CommandLedgerError::Conflict.into());
    }
    Ok(())
}
