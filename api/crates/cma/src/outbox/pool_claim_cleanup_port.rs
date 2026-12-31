//! Bind aborted claim cleanup to the existing provider and fenced Mongo transaction.

use std::sync::Arc;

use cma_sandbox_ops::{
    pool_cleanup::{CleanupObservation, CleanupOutcome, CleanupPort},
    pool_cleanup_delivery::{settle_claim, CleanupSettlementPort},
    pool_cleanup_rules::{
        cleanup_checkpoint_write, cleanup_provider_observation, cleanup_worker_reply,
        CheckpointWrite, CleanupCommit, CleanupWorkerReply, CleanupWriteFailure,
        ProviderClaimObservation, ProviderCleanupFailure,
    },
};
use layer2_core::warm_pool::{WarmPoolHolder, WarmPoolPoint};
use layer3_adapter::{agent_sandbox::AbortedClaimCheckpoint, AdapterError};

use crate::{
    agent_manager::relay::WakeAfterCommit,
    store::{
        outbox_debts::{
            AttemptError, ClaimToken, Origin, OutboxDebtStore, PoolClaimCleanupPayload,
            PoolClaimSettlement, WriteDisposition, WriterError,
        },
        warm_pools_v2::adapter_contract::{AbortedClaimAbsence, NativePoolControlV2Port},
    },
};

/// Minimal Layer-3 cleanup port for proving an aborted warm-pool claim is absent.
#[async_trait::async_trait]
pub(crate) trait PoolClaimCleanupPort: Send + Sync {
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence>;
}

/// Bridges any `NativePoolControlV2Port` implementation into `PoolClaimCleanupPort`.
pub(crate) struct NativePoolCleanupBridge {
    adapter: Arc<dyn NativePoolControlV2Port>,
}

impl NativePoolCleanupBridge {
    // formal: no decision — Retain the original provider adapter.
    pub(crate) fn port(adapter: Arc<dyn NativePoolControlV2Port>) -> Arc<dyn PoolClaimCleanupPort> {
        Arc::new(Self { adapter })
    }
}

#[async_trait::async_trait]
impl PoolClaimCleanupPort for NativePoolCleanupBridge {
    // formal: no decision — Forward the original claim and checkpoint to the provider.
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        self.adapter
            .delete_aborted_claim_and_confirm_absent(claim_name, expected_claim_key, checkpoint)
            .await
    }
}

/// Dependencies required by `OutboxWorker` to settle `PoolClaimCleanup` rows.
#[derive(Clone)]
pub(crate) struct PoolClaimCleanupEffects {
    pub adapter: Arc<dyn PoolClaimCleanupPort>,
    pub wake: WakeAfterCommit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PoolClaimCleanupOutcome {
    AlreadySettledInTx(WriteDisposition),
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

impl PoolClaimCleanupEffects {
    #[cfg(test)]
    pub(crate) async fn execute_fixture_claim(
        &self,
        store: &OutboxDebtStore,
        row: &crate::store::outbox_debts::DebtCandidate,
        claim: &mut ClaimToken,
        now_ms: i64,
    ) -> bool {
        let crate::store::outbox_debts::DebtPayload::PoolClaimCleanup(payload) = &row.payload
        else {
            panic!("expected pool cleanup");
        };
        assert!(claim.invalid().is_none());
        match self
            .execute(store, payload, row.origin.as_ref(), claim, &|| true, now_ms)
            .await
        {
            PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable) => false,
            PoolClaimCleanupOutcome::AlreadySettledInTx(WriteDisposition::Applied(
                layer2_core::OutboxStatus::Settled,
            )) => true,
            outcome => panic!("unexpected cleanup outcome: {outcome:?}"),
        }
    }

    // formal: core — Bind the original checkpoint, provider, and transaction, then project the selected worker reply. | cma_sandbox_ops::pool_cleanup_rules::cleanup_worker_reply
    pub(super) async fn execute(
        &self,
        store: &OutboxDebtStore,
        payload: &PoolClaimCleanupPayload,
        origin: Option<&Origin>,
        claim: &mut ClaimToken,
        current: &(dyn Fn() -> bool + Send + Sync),
        now_ms: i64,
    ) -> PoolClaimCleanupOutcome {
        let checkpoint = AbortedClaimCheckpoint {
            claim_uid: payload.claim_uid.clone(),
            sandbox_name: payload.last_known_sandbox_name.clone(),
            sandbox_uid: payload.last_known_sandbox_uid.clone(),
            pvc_uid: payload.last_known_pvc_uid.clone(),
        };
        let mut port = CleanupContext {
            effects: self,
            store,
            payload,
            origin,
            claim,
            now_ms,
        };
        let outcome = cma_sandbox_ops::pool_cleanup::cleanup(&mut port, &checkpoint, current).await;
        match cleanup_worker_reply(outcome, WriteDisposition::Superseded) {
            CleanupWorkerReply::Settled(disposition) => {
                PoolClaimCleanupOutcome::AlreadySettledInTx(disposition)
            }
            CleanupWorkerReply::Unavailable => {
                PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable)
            }
            CleanupWorkerReply::InvalidPayload => {
                PoolClaimCleanupOutcome::Permanent(AttemptError::InvalidPayload)
            }
            CleanupWorkerReply::AuthorityMismatch => {
                PoolClaimCleanupOutcome::Permanent(AttemptError::AuthorityMismatch)
            }
            CleanupWorkerReply::CustodyLost => PoolClaimCleanupOutcome::CustodyLost,
        }
    }
}

struct CleanupContext<'a> {
    effects: &'a PoolClaimCleanupEffects,
    store: &'a OutboxDebtStore,
    payload: &'a PoolClaimCleanupPayload,
    origin: Option<&'a Origin>,
    claim: &'a mut ClaimToken,
    now_ms: i64,
}

#[async_trait::async_trait]
impl CleanupPort for CleanupContext<'_> {
    type Checkpoint = AbortedClaimCheckpoint;
    type Commit = WriteDisposition;

    // formal: core — Project the provider's absence, checkpoint or refusal without changing its payload. | cma_sandbox_ops::pool_cleanup_rules::cleanup_provider_observation
    async fn observe(
        &mut self,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> CleanupObservation<AbortedClaimCheckpoint> {
        let observation = self
            .effects
            .adapter
            .delete_aborted_claim_and_confirm_absent(
                &self.payload.claim_name,
                &self.payload.claim_key,
                checkpoint,
            )
            .await;
        cleanup_provider_observation(match observation {
            Ok(AbortedClaimAbsence::ConfirmedAbsent { evidence_id }) => {
                Ok(ProviderClaimObservation::Absent(evidence_id))
            }
            Ok(AbortedClaimAbsence::NeedsCheckpoint(next)) => {
                Ok(ProviderClaimObservation::NeedsCheckpoint(next))
            }
            Ok(AbortedClaimAbsence::StillTerminating) => Ok(ProviderClaimObservation::Terminating),
            Err(AdapterError::Rejected(_)) => Err(ProviderCleanupFailure::Rejected),
            Err(_) => Err(ProviderCleanupFailure::Unavailable),
        })
    }

    // formal: core — Project the original Mongo reply for the cleanup checkpoint rule. | cma_sandbox_ops::pool_cleanup_rules::cleanup_checkpoint_write
    async fn checkpoint(&mut self, next: &AbortedClaimCheckpoint) -> CheckpointWrite {
        cleanup_checkpoint_write(
            self.store
                .checkpoint_pool_claim_cleanup(self.claim, next)
                .await
                .map_err(write_failure),
        )
    }

    // formal: no decision — Report the existing before-settle observation for the original claim origin.
    async fn before_settle(&mut self) {
        // FP4 may hold the proven-absent claim. The debt keeps its immutable origin.
        crate::warm_pools_v2::failpoints::reach(
            WarmPoolPoint::CleanupBeforeSettle,
            &[
                self.payload.claim_key.as_str(),
                self.payload.sandbox_id.as_str(),
            ],
            WarmPoolHolder {
                op_id: self.origin.map(|origin| origin.op_id.as_str()),
                op_fence: self.origin.map(|origin| origin.op_fence),
                claim_name: Some(self.payload.claim_name.as_str()),
                claim_uid: None,
                sandbox_id: Some(self.payload.sandbox_id.as_str()),
                pool_id: Some(self.payload.pool_id.as_str()),
            },
        )
        .await;
    }

    // formal: no decision — Delegate settlement after the existing absence and custody checks.
    async fn settle(&mut self, evidence: &str) -> CleanupOutcome<WriteDisposition> {
        settle_claim(self, evidence).await
    }
}

#[async_trait::async_trait]
impl CleanupSettlementPort for CleanupContext<'_> {
    type Disposition = WriteDisposition;
    type Pool = String;

    // formal: no decision — Forward every field of the existing fenced transaction receipt.
    async fn commit(
        &mut self,
        evidence: &str,
    ) -> Result<CleanupCommit<Self::Disposition, Self::Pool>, CleanupWriteFailure> {
        self.store
            .settle_pool_claim_cleanup_tx(
                self.claim,
                &self.payload.claim_key,
                evidence,
                self.now_ms,
            )
            .await
            .map(|receipt| CleanupCommit {
                disposition: receipt.disposition,
                pool: receipt.decremented_pool_id,
                deferred: receipt.deferred_for_finality,
            })
            .map_err(write_failure)
    }

    // formal: no decision — Publish the existing event with the exact committed disposition and decrement.
    fn committed(&self, evidence: &str, disposition: &WriteDisposition, pool: Option<&String>) {
        crate::warm_pools_v2::commit_events::pool_claim_cleanup_settled(
            self.payload,
            self.origin,
            &self.claim.debt_key,
            evidence,
            &PoolClaimSettlement {
                disposition: disposition.clone(),
                decremented_pool_id: pool.cloned(),
                deferred_for_finality: false,
            },
        );
    }

    // formal: no decision — Notify the exact pool returned by the committed decrement.
    fn wake(&self, pool: &String) {
        self.effects.wake.warm_pool_committed(pool);
    }
}

// formal: no decision — Project the Mongo error to its disposition category.
fn write_failure(error: WriterError) -> CleanupWriteFailure {
    match error {
        WriterError::Mongo(_) => CleanupWriteFailure::Unavailable,
        WriterError::Invalid(_) => CleanupWriteFailure::Invalid,
        WriterError::Superseded
        | WriterError::StaleFence
        | WriterError::Missing
        | WriterError::DuplicateConflict => CleanupWriteFailure::Superseded,
    }
}

#[cfg(test)]
#[path = "pool_claim_cleanup_tests.rs"]
mod tests;
