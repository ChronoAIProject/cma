//! Lend the member admission, the fences and the log proofs to the writer claims in Core Store.

use cma_core_store::agent_log_segments::{Head, TransactionLogError};
use cma_core_store::agent_worker_transaction::pending_adoption::lineage::fence_replacement;
use cma_core_store::child_writer_claims::{
    self, ClaimError, ClaimHolds, ClaimLog, ClaimOwner, ClaimReaders, OpenFailure, WriterClaim,
};
use cma_core_store::transaction_terminal::guarded::{AdmittedTransaction, GuardedSession};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentWorkClaimError, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox};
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
    let claim = WriterClaim {
        store,
        owner: ClaimOwner {
            member: store.admitted_owner_member(&agent.id),
            open,
            fence,
            fields: MongoSandboxStore::agent_work_owner_fields,
        },
        holds: ClaimHolds {
            adoption: |store, row, current, parent, session| {
                Box::pin(fence_replacement(
                    store.core(),
                    row,
                    current,
                    parent,
                    store.segment_adoption_enabled,
                    session,
                ))
            },
            adoption_marker: |claimed| (witness::FIELD, witness::pending_step(claimed)),
            retry,
            inspection_field: store
                .agent_inspection_parking
                .then_some(super::agent_inspection_park::FIELD),
            waits_for_parent: store.workspace_authority_retry,
        },
        log: ClaimLog {
            head,
            carry: |store, head, current, claimed, session| {
                Box::pin(active_proof::carry_claim(
                    store.logs(),
                    head,
                    current,
                    claimed,
                    session,
                ))
            },
        },
        readers: ClaimReaders {
            agent: super::agents::read_agent,
            sandbox: super::sandboxes::read_sandbox,
            create_owns_workspace: MongoSandboxStore::create_owns_workspace,
            envelope_filter: super::agent_capacity_recovery::source::envelope_filter,
        },
        settle,
    };
    child_writer_claims::persist_observed(
        &store.client,
        store.core(),
        expected_revision,
        agent,
        claim,
    )
    .await
}

/// Open a session under the admission of the member, and keep a timeout apart.
fn open<'a>(
    store: &'a MongoSandboxStore,
    member: Option<&'a str>,
) -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), OpenFailure>> {
    Box::pin(async move {
        store
            .open_admitted_session(member, store_deadline(), "child_writer_claim")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => OpenFailure::Timeout,
                AdmittedOpenError::Driver(error) => OpenFailure::Driver(error),
            })
    })
}

/// Fence the owner of the running work, and keep a failed read apart.
fn fence<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a AgentId,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), ClaimError>> {
    Box::pin(async move {
        store
            .fence_agent_effect_observed(agent, session)
            .await
            .map_err(|error| match error {
                ObservedFenceError::Read(error) => ClaimError::read(error),
                ObservedFenceError::Fence(FenceError::Domain(error)) => ClaimError::domain(error),
                ObservedFenceError::Fence(FenceError::Driver(error)) => ClaimError::driver(error),
            })
    })
}

/// Ask the retry hint of the owner, when hints are active.
fn retry<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    parent: &'a Sandbox,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
    Box::pin(async move {
        if !store.ownership_retry_hints_active() {
            return Ok(false);
        }
        let hint = ownership::server_row(store, &current.id, session).await?;
        Ok(hint.is_some_and(|(row, now)| ownership::holds(&row, current, parent, now)))
    })
}

// formal: no decision — Prove the head of the segmented log.
fn head<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    row: &'a Document,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<Option<Head>, TransactionLogError>> {
    Box::pin(async move {
        let source = ordinary::source(store.logs(), current, row, session).await?;
        Ok(source.map(|(head, _)| head))
    })
}

// formal: no decision — Finish the proof of an uncertain commit even when the caller goes away.
fn settle(
    proof: BoxFuture<'static, Result<bool, AgentWorkClaimError>>,
) -> BoxFuture<'static, Result<Result<bool, AgentWorkClaimError>, String>> {
    Box::pin(wait_for_reconciliation("writer claim commit", proof))
}
