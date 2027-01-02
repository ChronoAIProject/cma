//! Give the bound first message of an Agent the rows, the readers and the operations of this store.
use cma_core_store::trigger_first_messages::{
    self as messages,
    attachment::{self, AttachmentWork},
    execution::{self, ExecutionRows},
    projection::{self, ClosingWork},
    replay, BindingRows,
};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, TriggerExecutionProof, TriggerFirstMessageBinding,
};
use layer2_core::sandbox::store::{AgentAdmission, AgentConversationMutation, SandboxStoreError};
use layer2_core::sandbox::Agent;
use layer2_core::trigger_domain::Launch;
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection, Database};

use super::agent_admission::ApplyError;
use super::agent_log_integrity::TransactionLogError;
use super::agent_log_segments::admission::first_message::reservation;
use super::agent_ownership::FenceError;
use super::agents::read_agent;
use super::resource_access::read_inventory_policy;
use super::sandbox_mongo::MongoSandboxStore;
use super::sandboxes::read_sandbox;
use super::trigger_definitions::{decode_launch_aggregate, require_input_protocol_document};

#[cfg(test)]
pub(in crate::store) use cma_core_store::sandbox_storage::agent_records::TRIGGER_BINDING_FIELD as FIELD;
pub(in crate::store) use messages::{
    bind_first_message as hydrate, require_launch_binding, COLLECTION,
};

// formal: no decision — Open the database that holds the Agents.
fn database(store: &MongoSandboxStore) -> Database {
    store.client.database(&store.agents.namespace().db)
}

// formal: no decision — Open the collection of the bindings beside the Agents.
pub(in crate::store) fn collection(store: &MongoSandboxStore) -> Collection<Document> {
    messages::collection(&database(store))
}

// formal: no decision — Lend the rows of a binding with the readers of this store.
fn binding_rows<'a>(store: &'a MongoSandboxStore, database: &'a Database) -> BindingRows<'a> {
    BindingRows {
        database,
        commands: &store.agent_commands,
        provenance: &store.agent_creation_provenance,
        read_provenance: super::agent_provenance::read,
        read_launch: decode_launch_aggregate,
        require_input: require_input_protocol_document,
    }
}

// formal: no decision — Lend the rows of an execution with the readers of this store.
fn execution_rows<'a>(store: &'a MongoSandboxStore, database: &'a Database) -> ExecutionRows<'a> {
    ExecutionRows {
        core: store.core(),
        binding: binding_rows(store, database),
        agents: &store.agents,
        command_orders: &store.agent_command_orders,
        sandboxes: &store.sandboxes,
        policies: &store.resource_policies,
        read_agent,
        read_sandbox,
        read_policy: read_inventory_policy,
    }
}

/// Create both unique indexes one after the other.
pub(in crate::store) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    for index in messages::indexes() {
        super::schema::startup_indexes(&collection(store), [index])
            .await
            .map_err(|error| layer2_core::StoreError::Unavailable(error.to_string()))?;
    }
    Ok(())
}

// formal: no decision — Lend the rows of the binding to its proof.
pub(in crate::store) async fn require_receipt(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
    let database = database(store);
    replay::receipt(binding_rows(store, &database), agent, session, false).await
}

// formal: no decision — Lend the database of the bindings.
pub(in crate::store) async fn legacy(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<(), SandboxStoreError> {
    messages::require_unbound(&database(store), agent).await
}

// formal: no decision — Lend the rows of the binding to its proof.
pub(in crate::store) async fn require_command_receipt(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let database = database(store);
    replay::require_command(binding_rows(store, &database), agent, session, false).await
}

// formal: no decision — Lend the rows of the binding to its proof on a snapshot.
pub(in crate::store) async fn require_command_receipt_snapshot(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let database = database(store);
    replay::require_command(binding_rows(store, &database), agent, session, true).await
}

// formal: no decision — Lend the rows, the readers and both reservations.
pub(in crate::store) async fn attach(
    store: &MongoSandboxStore,
    launch: Option<&Launch>,
    admission: &AgentAdmission,
    agent: &mut Agent,
    startup_fence: Option<u64>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let database = database(store);
    let work = AttachmentWork {
        reservation: reservation(store),
        binding: binding_rows(store, &database),
        sandboxes: &store.sandboxes,
        read_sandbox,
    };
    attachment::attach(work, launch, admission, agent, startup_fence, session).await
}

// formal: no decision — Lend the client and the rows of the execution.
pub(in crate::store) async fn proof(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let database = database(store);
    execution::proof(&store.client, execution_rows(store, &database), command).await
}

// formal: no decision — Lend the rows of the execution.
pub(in crate::store) async fn proof_in_session(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<TriggerExecutionProof, SandboxStoreError> {
    let database = database(store);
    execution::proof_in_session(execution_rows(store, &database), command, session).await
}

// formal: no decision — Lend the client and the rows of the execution.
pub(in crate::store) async fn ready_for_claim(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
) -> Result<(), SandboxStoreError> {
    let database = database(store);
    execution::ready_for_claim(&store.client, execution_rows(store, &database), command).await
}

// formal: no decision — Lend the rows of the binding.
pub(in crate::store) async fn require_mutation(
    store: &MongoSandboxStore,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    let database = database(store);
    execution::require_mutation(binding_rows(store, &database), current, mutation, session).await
}

/// Lend the rows and the fence of the Agent's writer.
pub(in crate::store) async fn project_terminal(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let database = database(store);
    let work = ClosingWork {
        store: store.logs(),
        binding: binding_rows(store, &database),
        fence_agent: |store, id, session| {
            Box::pin(async move {
                let held = store.fence_agent_effect_transaction(id, session).await;
                held.map_err(fence_error)
            })
        },
    };
    projection::close_undispatched(work, command, session).await
}

/// Keep the error of the store or of the driver.
fn fence_error(error: FenceError) -> TransactionLogError {
    match error {
        FenceError::Domain(error) => TransactionLogError::Domain(error),
        FenceError::Driver(error) => TransactionLogError::Driver(error),
    }
}
