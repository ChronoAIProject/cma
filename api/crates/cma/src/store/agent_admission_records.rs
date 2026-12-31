//! Give the core store's admission replay the readers of this store.

use cma_core_store::agent_admission::records::{
    existing_admission_reader, reused_admission_reader, AdmissionRecords, BoundReplay,
};
use cma_core_store::agent_log_segments::startup_failure::claim::StartupCommandWitness;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::CoreStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentCreationProvenance, Sandbox};
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::ClientSession;

use super::agent_log_integrity::TransactionLogError;
use super::agent_log_segments::admission;
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};

pub(super) use cma_core_store::agent_admission::binding_id;
pub(super) use cma_core_store::agent_admission::records::{
    reconcile_created, replay_after_duplicate, replay_at_snapshot, replay_in_transaction,
    AdmissionReceipt, CreatedReceipt, ReusedReceipt,
};

#[path = "agent_admission_records/source_port.rs"]
mod source;

impl AdmissionRecords for MongoSandboxStore {
    fn core_store(&self) -> &CoreStore {
        self.core()
    }

    fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(row)
    }

    fn startup_witness<'a>(
        &'a self,
        agent_row: &'a Document,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<StartupCommandWitness, GuardedWriteError>> {
        Box::pin(admission::first_message::command_witness(
            self, agent_row, agent, session,
        ))
    }

    fn require_publication<'a>(
        &'a self,
        replay: BoundReplay<'a>,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(admission::replay::require(
            self,
            replay.admission,
            replay.agent,
            replay.agent_row,
            replay.binding,
            session,
            snapshot,
        ))
    }

    fn require_command_receipt<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
        use super::trigger_first_messages as triggers;
        if snapshot {
            Box::pin(triggers::require_command_receipt_snapshot(
                self, agent, session,
            ))
        } else {
            Box::pin(triggers::require_command_receipt(self, agent, session))
        }
    }

    fn creation_provenance<'a>(
        &'a self,
        agent_id: &'a str,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<AgentCreationProvenance>, SandboxStoreError>> {
        Box::pin(async move {
            let row = cma_core_store::agent_admission::find_at_snapshot(
                &self.agent_creation_provenance,
                doc! { "_id": agent_id },
                session,
            );
            row.await?
                .as_ref()
                .map(super::agent_provenance::read)
                .transpose()
        })
    }
}

/// Unknown legacy reuse reads its receipt without reapplying admission.
pub(in crate::store) async fn reconcile_existing(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    expected: AgentCreation,
    at: Option<Timestamp>,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let read = existing_admission_reader(store.clone(), admission.clone(), expected, at)?;
    wait_for_reconciliation("existing Agent admission commit", read)
        .await
        .map_err(SandboxStoreError::Unavailable)?
}

/// Unknown reuse never restarts admission or allocates another publication key.
pub(in crate::store) async fn reconcile_reused(
    store: &MongoSandboxStore,
    admission: &AgentAdmission,
    receipt: Box<ReusedReceipt>,
    at: Option<Timestamp>,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    let read = reused_admission_reader(store.clone(), admission.clone(), receipt, at)?;
    wait_for_reconciliation("segmented Agent reuse", read)
        .await
        .map_err(SandboxStoreError::Unavailable)?
}
