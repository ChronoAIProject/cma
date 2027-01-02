//! Lend the member admission, the fences and the log proofs to the writer claims in Core Store.

use cma_core_store::agent_log_segments::{Head, TransactionLogError};
use cma_core_store::agent_worker_transaction::pending_adoption::lineage::fence_replacement;
use cma_core_store::child_writer_claims::rules::{
    claim_retry_hint_agent, claim_retry_hint_evidence,
};
use cma_core_store::child_writer_claims::{
    self, ClaimError, ClaimHolds, ClaimLog, ClaimOwner, ClaimReaders, OpenFailure, WriterClaim,
};
use cma_core_store::transaction_terminal::guarded::{AdmittedTransaction, GuardedSession};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{AgentWorkClaimError, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox};
use layer2_core::AgentId;
use mongodb::bson::{DateTime, Document};
use mongodb::ClientSession;
use std::future::Future;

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
            retry: |store, current, parent, session| {
                Box::pin(async move {
                    retry(
                        store.ownership_retry_hints_active(),
                        current,
                        parent,
                        move |id| ownership::server_row(store, id, session),
                    )
                    .await
                })
            },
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
// formal: blocked — Check only enabled retry hints on the caller's session. | MongoDB driver and BSON | Core Store decision: child_writer_claims::rules::claim_retry_hint_agent. The original hint evaluator receives the same row and server time, Agent and parent. Also decided by child_writer_claims::rules::claim_retry_hint_evidence. | store::child_writer_claims::retry_tests::a_final_claim_reads_only_enabled_retry_hints
async fn retry<'a, ReadHint>(
    enabled: bool,
    current: &'a Agent,
    parent: &Sandbox,
    read_hint: impl FnOnce(&'a AgentId) -> ReadHint,
) -> Result<bool, SandboxStoreError>
where
    ReadHint: Future<Output = Result<Option<(Document, DateTime)>, SandboxStoreError>>,
{
    let Some(id) = claim_retry_hint_agent(enabled, &current.id) else {
        return Ok(false);
    };
    let hint = read_hint(id).await?;
    let Some(((row, now), current, parent)) = claim_retry_hint_evidence(hint, current, parent)
    else {
        return Ok(false);
    };
    Ok(ownership::holds(&row, current, parent, now))
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use crate::store::agent_access_tools::fixtures::sandbox;
    use crate::store::agent_log_segments::mongo_tests::fixtures::agent;

    #[tokio::test]
    async fn a_final_claim_reads_only_enabled_retry_hints() {
        let mut parent = sandbox("final-claim-hints");
        let current = agent();
        parent.id = current.sandbox_id.clone();

        let mut reads = 0;
        assert!(!retry(false, &current, &parent, |_| {
            reads += 1;
            std::future::ready(Ok(None))
        })
        .await
        .unwrap());
        assert_eq!(reads, 0);

        assert!(!retry(true, &current, &parent, |id| {
            assert_eq!(id, &current.id);
            reads += 1;
            std::future::ready(Ok(None))
        })
        .await
        .unwrap());
        assert_eq!(reads, 1);

        let error = retry(true, &current, &parent, |id| {
            assert_eq!(id, &current.id);
            std::future::ready(Err(SandboxStoreError::Unavailable(
                "retry hint read".into(),
            )))
        })
        .await;
        assert!(
            matches!(error, Err(SandboxStoreError::Unavailable(detail)) if detail == "retry hint read")
        );
    }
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
