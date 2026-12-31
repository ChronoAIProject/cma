//! Outbox execution for `CompensationDebtKind::PoolClaimCleanup`.
//!
//! Cleanup and lease accounting follow this order.
//! 1. Delete the aborted claim (and any bound unowned pod/sandbox) and prove
//!    `AbortedClaimAbsence::ConfirmedAbsent { evidence_id }` BEFORE touching Mongo.
//! 2. If `StillTerminating`, return retryable WITHOUT decrementing `active_claims`.
//! 3. Once absence is proven, run the single-transaction atomic settlement
//!    (`outbox_debts -> Settled` + `pool_claim_leases.find_one_and_delete` +
//!    `warm_pool_targets_v2.$inc { active_claims: -1 }`).
//! 4. When `active_claims` was actually decremented, notify `WakeAfterCommit::warm_pool_committed`.

use std::sync::Arc;

use cma_sandbox_ops::{
    pool_cleanup::{CleanupObservation, CleanupOutcome, CleanupPort},
    pool_cleanup_rules::CheckpointWrite,
};
use layer2_core::warm_pool::{WarmPoolHolder, WarmPoolPoint};
use layer3_adapter::{agent_sandbox::AbortedClaimCheckpoint, AdapterError};

use crate::{
    agent_manager::relay::WakeAfterCommit,
    store::{
        outbox_debts::{
            AttemptError, ClaimToken, Origin, OutboxDebtStore, PoolClaimCleanupPayload,
            WriteDisposition, WriterError,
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
    pub(crate) fn port(adapter: Arc<dyn NativePoolControlV2Port>) -> Arc<dyn PoolClaimCleanupPort> {
        Arc::new(Self { adapter })
    }
}

#[async_trait::async_trait]
impl PoolClaimCleanupPort for NativePoolCleanupBridge {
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

    pub(super) async fn execute(
        &self,
        store: &OutboxDebtStore,
        payload: &PoolClaimCleanupPayload,
        origin: Option<&Origin>,
        claim: &mut ClaimToken,
        current: &(dyn Fn() -> bool + Send + Sync),
        now_ms: i64,
    ) -> PoolClaimCleanupOutcome {
        let checkpoint = payload.checkpoint();
        let mut port = CleanupContext {
            effects: self,
            store,
            payload,
            origin,
            claim,
            now_ms,
        };
        match cma_sandbox_ops::pool_cleanup::cleanup(&mut port, &checkpoint, current).await {
            CleanupOutcome::Committed(disposition) => {
                PoolClaimCleanupOutcome::AlreadySettledInTx(disposition)
            }
            CleanupOutcome::Retry => PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable),
            CleanupOutcome::Invalid => {
                PoolClaimCleanupOutcome::Permanent(AttemptError::InvalidPayload)
            }
            CleanupOutcome::Rejected => {
                PoolClaimCleanupOutcome::Permanent(AttemptError::AuthorityMismatch)
            }
            CleanupOutcome::Superseded => {
                PoolClaimCleanupOutcome::AlreadySettledInTx(WriteDisposition::Superseded)
            }
            CleanupOutcome::CustodyLost => PoolClaimCleanupOutcome::CustodyLost,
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

    async fn observe(
        &mut self,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> CleanupObservation<AbortedClaimCheckpoint> {
        match self
            .effects
            .adapter
            .delete_aborted_claim_and_confirm_absent(
                &self.payload.claim_name,
                &self.payload.claim_key,
                checkpoint,
            )
            .await
        {
            Ok(AbortedClaimAbsence::ConfirmedAbsent { evidence_id }) => {
                CleanupObservation::Absent(evidence_id)
            }
            Ok(AbortedClaimAbsence::NeedsCheckpoint(next)) => {
                CleanupObservation::NeedsCheckpoint(next)
            }
            Ok(AbortedClaimAbsence::StillTerminating) => CleanupObservation::Retry,
            Err(AdapterError::Rejected(_)) => CleanupObservation::Rejected,
            Err(_) => CleanupObservation::Retry,
        }
    }

    async fn checkpoint(&mut self, next: &AbortedClaimCheckpoint) -> CheckpointWrite {
        match self
            .store
            .checkpoint_pool_claim_cleanup(self.claim, next)
            .await
        {
            Ok(true) => CheckpointWrite::Recorded,
            Err(WriterError::Mongo(_)) => CheckpointWrite::Unavailable,
            Err(WriterError::Invalid(_)) => CheckpointWrite::Invalid,
            Ok(false) | Err(_) => CheckpointWrite::Superseded,
        }
    }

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

    async fn settle(&mut self, evidence: &str) -> CleanupOutcome<WriteDisposition> {
        match self
            .store
            .settle_pool_claim_cleanup_tx(
                self.claim,
                &self.payload.claim_key,
                evidence,
                self.now_ms,
            )
            .await
        {
            Ok(settlement) if settlement.deferred_for_finality => CleanupOutcome::Retry,
            Ok(settlement) => {
                crate::warm_pools_v2::commit_events::pool_claim_cleanup_settled(
                    self.payload,
                    self.origin,
                    &self.claim.debt_key,
                    evidence,
                    &settlement,
                );
                if let Some(pool_id) = settlement.decremented_pool_id {
                    self.effects.wake.warm_pool_committed(&pool_id);
                }
                CleanupOutcome::Committed(settlement.disposition)
            }
            Err(WriterError::Mongo(_)) => CleanupOutcome::Retry,
            Err(WriterError::Invalid(_)) => CleanupOutcome::Invalid,
            Err(
                WriterError::Superseded
                | WriterError::StaleFence
                | WriterError::Missing
                | WriterError::DuplicateConflict,
            ) => CleanupOutcome::Superseded,
        }
    }
}

#[cfg(test)]
#[path = "pool_claim_cleanup_tests.rs"]
mod tests;
