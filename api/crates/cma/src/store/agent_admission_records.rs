//! Give the core store's admission replay the readers of this store.

use cma_core_store::agent_admission::records::{
    self, BoundReplay, CreatedEvidence, ReplayEvidence,
};
use cma_core_store::agent_admission_errors::helper_error::HelperError;
use cma_core_store::agent_log_segments::startup_failure::claim::StartupCommandWitness;
use cma_core_store::guarded::GuardedWriteError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentAdmission, AgentAdmissionResult, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentCreationProvenance};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::agent_log_integrity::TransactionLogError;
use super::agent_log_segments::admission;
use super::sandbox_mongo::MongoSandboxStore;

pub(super) use cma_core_store::agent_admission::records::AdmissionReceipt;
#[cfg(test)]
pub(super) use cma_core_store::agent_admission::{
    binding_id,
    records::{CreatedReceipt, ReusedReceipt},
};

#[path = "agent_admission_records/source_port.rs"]
mod source;

#[cfg(test)]
#[path = "agent_admission_records/readback.rs"]
mod readback;
#[cfg(test)]
pub(super) use readback::{
    reconcile_created, reconcile_existing, reconcile_reused, replay_after_duplicate,
};

/// The rows that prove an admission and still belong to this package.
pub(super) static EVIDENCE: CreatedEvidence<MongoSandboxStore> = CreatedEvidence {
    replay: ReplayEvidence {
        core: MongoSandboxStore::core,
        startup_witness,
        require_publication,
        require_command_receipt,
    },
    read_sandbox: super::sandboxes::read_sandbox,
    creation_provenance,
};

pub(super) async fn replay_in_transaction(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Option<AdmissionReceipt>, HelperError> {
    records::replay_in_transaction(store.logs(), &EVIDENCE.replay, admission, session).await
}

pub(super) async fn replay_at_snapshot(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    session: &mut ClientSession,
) -> Result<Option<AgentAdmissionResult>, SandboxStoreError> {
    records::replay_at_snapshot(store.logs(), &EVIDENCE.replay, admission, session).await
}

fn startup_witness<'a>(
    store: &'a MongoSandboxStore,
    agent_row: &'a Document,
    agent: &'a Agent,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>> {
    Box::pin(admission::first_message::command_witness(
        store, agent_row, agent, session,
    ))
}

fn require_publication<'a>(
    store: &'a MongoSandboxStore,
    replay: BoundReplay<'a>,
    session: &'a mut ClientSession,
    snapshot: bool,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(admission::replay::require(
        store.logs(),
        replay.admission,
        replay.agent,
        replay.agent_row,
        replay.binding,
        session,
        snapshot,
    ))
}

fn require_command_receipt<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a Agent,
    session: &'a mut ClientSession,
    snapshot: bool,
) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
    use super::trigger_first_messages as triggers;
    if snapshot {
        Box::pin(triggers::require_command_receipt_snapshot(
            store, agent, session,
        ))
    } else {
        Box::pin(triggers::require_command_receipt(store, agent, session))
    }
}

fn creation_provenance<'a>(
    store: &'a MongoSandboxStore,
    agent_id: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<Option<AgentCreationProvenance>, SandboxStoreError>> {
    Box::pin(async move {
        let row = cma_core_store::agent_admission::find_at_snapshot(
            &store.agent_creation_provenance,
            doc! { "_id": agent_id },
            session,
        );
        row.await?
            .as_ref()
            .map(super::agent_provenance::read)
            .transpose()
    })
}
