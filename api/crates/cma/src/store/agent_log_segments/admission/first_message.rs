//! Give the first command of an admitted Agent the rows and the reservation of this store.
use cma_core_store::agent_admission::first_command::{self, EvidenceRows, ReservationWork};
use cma_core_store::agent_log_segments::startup_failure::claim::StartupCommandWitness;
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{store::AgentAdmission, Agent, Sandbox};
use mongodb::bson::{Bson, Document};
use mongodb::ClientSession;

use crate::store::agent_admission::ApplyError;
use crate::store::agent_commands;
use crate::store::resource_access::read_inventory_policy;
use crate::store::sandbox_mongo::MongoSandboxStore;

pub(in crate::store) use crate::store::agent_admission::{
    command_ids_at, input_evidence, ADMISSION_INPUT,
};
pub(in crate::store) use first_command::command_guard_error;
pub(super) use first_command::AdmissionPath;

// formal: no decision — Lend the four collections that keep the evidence of a first command.
pub(super) fn evidence_rows(store: &MongoSandboxStore) -> EvidenceRows<'_> {
    EvidenceRows {
        agents: &store.agents,
        commands: &store.agent_commands,
        reuse_bindings: &store.agent_reuse_bindings,
        model_budget: &store.model_budget,
    }
}

// formal: no decision — Lend the policy reader and both reservations of this store.
pub(super) fn reservation(store: &MongoSandboxStore) -> ReservationWork<'_, MongoSandboxStore> {
    ReservationWork {
        store,
        agents: &store.agents,
        policies: &store.resource_policies,
        read_policy: read_inventory_policy,
        reserve_startup: |store, request, cause, session| {
            Box::pin(async move {
                let reserved = store.reserve_startup(session, request, cause).await;
                reserved.map_err(command_error)
            })
        },
        reserve: |store, request, cause, session| {
            Box::pin(async move {
                agent_commands::reserve::apply_with_cause(store, request, cause, session)
                    .await
                    .map_err(command_error)
            })
        },
    }
}

// formal: no decision — Lend the reservations.
pub(super) async fn reserve(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    agent: &Agent,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<AdmissionReceipt, ApplyError> {
    first_command::reserve(reservation(store), admission, agent, sandbox, session).await
}

// formal: no decision — Lend the Agent collection.
pub(in crate::store) async fn startup_lease(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    first_command::startup_lease(&store.agents, agent, session).await
}

// formal: no decision — Lend the evidence rows.
pub(super) async fn record(
    store: &MongoSandboxStore,
    agent: &Agent,
    command: Option<&AdmissionReceipt>,
    admission_input: Bson,
    fence: u64,
    session: &mut ClientSession,
) -> Result<Option<String>, ApplyError> {
    first_command::record(
        evidence_rows(store),
        agent,
        command,
        admission_input,
        fence,
        session,
    )
    .await
}

// formal: no decision — Lend the evidence rows.
pub(in crate::store) async fn command_witness(
    store: &MongoSandboxStore,
    agent_row: &Document,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<StartupCommandWitness, GuardedWriteError> {
    first_command::command_witness(evidence_rows(store), agent_row, agent, session).await
}

/// Map a refused command to the store error of its ledger and keep the driver error.
pub(in crate::store) fn command_error(error: agent_commands::ApplyError) -> ApplyError {
    match error {
        agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(agent_commands::binding::domain_error(error))
        }
        agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

// formal: no decision — Lend the command collection.
pub(in crate::store) async fn release_matches(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    expected: &AdmissionReceipt,
    expected_operation: &Document,
    session: &mut ClientSession,
) -> Result<bool, GuardedWriteError> {
    first_command::release_matches(
        &store.agent_commands,
        agent,
        lease,
        expected,
        expected_operation,
        session,
    )
    .await
}
