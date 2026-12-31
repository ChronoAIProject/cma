//! Lend the member admission, the fences and the log proofs to the writer claims in Core Store.

use cma_core_store::agent_log_segments::{Head, TransactionLogError};
use cma_core_store::child_writer_claims::{self, ClaimError, OpenFailure, WriterClaimPort};
use cma_core_store::transaction_terminal::guarded::{AdmittedTransaction, GuardedSession};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentWorkClaimError, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer2_core::AgentId;
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::agent_failure_pacing::ownership;
use super::agent_log_segments::{active_proof, ordinary};
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_ownership::{FenceError, ObservedFenceError};
use super::agent_worker_transaction::pending_adoption::witness;
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};

#[cfg(test)]
pub(super) async fn persist(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: Box<Agent>,
) -> Result<bool, SandboxStoreError> {
    persist_observed(store, expected_revision, agent)
        .await
        .map_err(|error| error.store_error)
}

// formal: no decision — Bind the store and its MongoDB client to the writer claims in Core Store.
pub(super) async fn persist_observed(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: Box<Agent>,
) -> Result<bool, AgentWorkClaimError> {
    child_writer_claims::persist_observed(
        &store.client,
        store.core(),
        store,
        expected_revision,
        agent,
    )
    .await
}

impl WriterClaimPort for MongoSandboxStore {
    fn owner_member(&self, agent: &AgentId) -> Option<String> {
        self.admitted_owner_member(agent)
    }

    fn open_session<'a>(
        &'a self,
        member: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), OpenFailure>> {
        Box::pin(async move {
            self.open_admitted_session(member, store_deadline(), "child_writer_claim")
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => OpenFailure::Timeout,
                    AdmittedOpenError::Driver(error) => OpenFailure::Driver(error),
                })
        })
    }

    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(document)
    }

    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        super::sandboxes::read_sandbox(document)
    }

    fn create_owns_workspace(row: &Document, workspace: &Workspace) -> bool {
        MongoSandboxStore::create_owns_workspace(row, workspace)
    }

    fn fence_effect<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ClaimError>> {
        Box::pin(async move {
            self.fence_agent_effect_observed(agent, session)
                .await
                .map_err(|error| match error {
                    ObservedFenceError::Read(error) => ClaimError::read(error),
                    ObservedFenceError::Fence(FenceError::Domain(error)) => {
                        ClaimError::domain(error)
                    }
                    ObservedFenceError::Fence(FenceError::Driver(error)) => {
                        ClaimError::driver(error)
                    }
                })
        })
    }

    fn fence_adoption<'a>(
        &'a self,
        row: &'a Document,
        current: &'a Agent,
        parent: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, TransactionLogError>> {
        Box::pin(witness::fence_replacement(
            self, row, current, parent, session,
        ))
    }

    fn retry_is_held<'a>(
        &'a self,
        current: &'a Agent,
        parent: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(async move {
            if !self.ownership_retry_hints_active() {
                return Ok(false);
            }
            let hint = ownership::server_row(self, &current.id, session).await?;
            Ok(hint.is_some_and(|(row, now)| ownership::holds(&row, current, parent, now)))
        })
    }

    fn inspection_field(&self) -> Option<&'static str> {
        self.agent_inspection_parking
            .then_some(super::agent_inspection_park::FIELD)
    }

    fn waits_for_parent(&self) -> bool {
        self.workspace_authority_retry
    }

    fn log_head<'a>(
        &'a self,
        current: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Head>, TransactionLogError>> {
        Box::pin(async move {
            let source = ordinary::source(self, current, row, session).await?;
            Ok(source.map(|(head, _)| head))
        })
    }

    fn carry_log_proof<'a>(
        &'a self,
        head: &'a Head,
        current: &'a Agent,
        claimed: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(active_proof::carry_claim(
            self, head, current, claimed, session,
        ))
    }

    fn envelope_filter(current: &Agent, row: &Document) -> Result<Document, SandboxStoreError> {
        super::agent_capacity_recovery::source::envelope_filter(current, row)
    }

    fn adoption_marker(claimed: &Agent) -> (&'static str, bool) {
        (witness::FIELD, witness::pending_step(claimed))
    }

    fn owner_fields(
        &self,
        agent: &AgentId,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        self.agent_work_owner_fields(agent, fields)
    }

    fn carry_integrity(
        row: &Document,
        current: &Agent,
        claimed: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError> {
        super::agent_log_integrity::carry_integrity_for_revision(row, current, claimed, fields)
    }

    fn settle(
        proof: BoxFuture<'static, Result<bool, AgentWorkClaimError>>,
    ) -> BoxFuture<'static, Result<Result<bool, AgentWorkClaimError>, String>> {
        Box::pin(wait_for_reconciliation("writer claim commit", proof))
    }
}
