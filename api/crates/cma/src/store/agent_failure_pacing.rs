//! Give the core store's retry pacing the readers and sessions of this store.
use layer2_core::sandbox::store::{AgentRetryObservation, AgentWorkMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogKind};
use mongodb::bson::Document;

use super::sandbox_mongo::MongoSandboxStore;
use cma_core_store::agent_failure_pacing::StoredReaders;

mod retained_connection;
pub(crate) use retained_connection::{
    ConnectionRetryAdmission, ConnectionRetryObservation, ConnectionRetryRefusal,
};

#[cfg(test)]
pub(super) use cma_core_store::agent_failure_pacing::command_generation;
pub(super) use cma_core_store::agent_failure_pacing::Decision;
pub(super) mod discovery;
#[cfg(test)]
use cma_core_store::agent_failure_pacing::FIELD;
#[cfg(test)]
pub(super) use discovery::assert_bad_startup_row_does_not_hide_next;
#[cfg(test)]
mod discovery_scope_tests;
pub(in crate::store) mod ownership;

const READERS: StoredReaders = StoredReaders {
    agent: super::agents::read_agent,
    versions: super::work_schema::for_named,
};

pub(super) async fn record(
    store: &MongoSandboxStore,
    mutation: &AgentWorkMutation,
    observed: &AgentRetryObservation,
) -> Result<(), SandboxStoreError> {
    record_with_marker(store, mutation, observed, None).await
}

pub(super) async fn record_with_marker(
    store: &MongoSandboxStore,
    mutation: &AgentWorkMutation,
    observed: &AgentRetryObservation,
    repeated: Option<&AgentLogKind>,
) -> Result<(), SandboxStoreError> {
    store
        .core()
        .record_failure_pacing(READERS, mutation, observed, repeated)
        .await
}

pub(super) async fn decision(
    store: &MongoSandboxStore,
    row: &Document,
    agent: &Agent,
    now: &str,
) -> Result<Decision, SandboxStoreError> {
    store
        .core()
        .failure_pacing_decision(READERS, row, agent, now)
        .await
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
