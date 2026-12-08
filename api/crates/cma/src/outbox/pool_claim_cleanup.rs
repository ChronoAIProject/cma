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
        claim: &ClaimToken,
        now_ms: i64,
    ) -> bool {
        let crate::store::outbox_debts::DebtPayload::PoolClaimCleanup(payload) = &row.payload
        else {
            panic!("expected pool cleanup");
        };
        assert!(claim.invalid().is_none());
        let mut claim = claim.clone();
        match self
            .execute(
                store,
                payload,
                row.origin.as_ref(),
                &mut claim,
                &|| true,
                now_ms,
            )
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
        if !current() {
            return PoolClaimCleanupOutcome::CustodyLost;
        }
        let checkpoint = payload.checkpoint();
        let mut absence = self
            .adapter
            .delete_aborted_claim_and_confirm_absent(
                &payload.claim_name,
                &payload.claim_key,
                &checkpoint,
            )
            .await;
        if let Ok(AbortedClaimAbsence::NeedsCheckpoint(next)) = absence {
            if !current() {
                return PoolClaimCleanupOutcome::CustodyLost;
            }
            match store.checkpoint_pool_claim_cleanup(claim, &next).await {
                Ok(true) => {
                    if !current() {
                        return PoolClaimCleanupOutcome::CustodyLost;
                    }
                    // Checkpoint is durable with majority write concern; issue
                    // the provider delete immediately instead of waiting a poll tick.
                    absence = self
                        .adapter
                        .delete_aborted_claim_and_confirm_absent(
                            &payload.claim_name,
                            &payload.claim_key,
                            &next,
                        )
                        .await;
                }
                Err(WriterError::Mongo(_)) => {
                    return PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable);
                }
                Ok(false) => {
                    return PoolClaimCleanupOutcome::AlreadySettledInTx(
                        WriteDisposition::Superseded,
                    );
                }
                Err(WriterError::Invalid(_)) => {
                    return PoolClaimCleanupOutcome::Permanent(AttemptError::InvalidPayload);
                }
                Err(_) => {
                    return PoolClaimCleanupOutcome::AlreadySettledInTx(
                        WriteDisposition::Superseded,
                    );
                }
            }
        }
        let evidence_id = match absence {
            Ok(AbortedClaimAbsence::ConfirmedAbsent { evidence_id }) => evidence_id,
            Ok(AbortedClaimAbsence::NeedsCheckpoint(next)) => {
                if !current() {
                    return PoolClaimCleanupOutcome::CustodyLost;
                }
                match store.checkpoint_pool_claim_cleanup(claim, &next).await {
                    Ok(true) | Err(WriterError::Mongo(_)) => {
                        return PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable);
                    }
                    Ok(false) => {
                        return PoolClaimCleanupOutcome::AlreadySettledInTx(
                            WriteDisposition::Superseded,
                        );
                    }
                    Err(WriterError::Invalid(_)) => {
                        return PoolClaimCleanupOutcome::Permanent(AttemptError::InvalidPayload);
                    }
                    Err(_) => {
                        return PoolClaimCleanupOutcome::AlreadySettledInTx(
                            WriteDisposition::Superseded,
                        );
                    }
                }
            }
            // Keep the claim counted until termination completes.
            Ok(AbortedClaimAbsence::StillTerminating) => {
                return PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable);
            }
            Err(AdapterError::Rejected(_)) => {
                return PoolClaimCleanupOutcome::Permanent(AttemptError::AuthorityMismatch);
            }
            Err(_) => {
                return PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable);
            }
        };
        // FP4: a qualification build may hold the proven-absent claim before settling it.
        // The debt's immutable origin is the operation and fence that guarded the claim.
        crate::warm_pools_v2::failpoints::reach(
            WarmPoolPoint::CleanupBeforeSettle,
            &[payload.claim_key.as_str(), payload.sandbox_id.as_str()],
            WarmPoolHolder {
                op_id: origin.map(|origin| origin.op_id.as_str()),
                op_fence: origin.map(|origin| origin.op_fence),
                claim_name: Some(payload.claim_name.as_str()),
                claim_uid: None,
                sandbox_id: Some(payload.sandbox_id.as_str()),
                pool_id: Some(payload.pool_id.as_str()),
            },
        )
        .await;
        if !current() {
            return PoolClaimCleanupOutcome::CustodyLost;
        }
        match store
            .settle_pool_claim_cleanup_tx(claim, &payload.claim_key, &evidence_id, now_ms)
            .await
        {
            Ok(settlement) if settlement.deferred_for_finality => {
                PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable)
            }
            Ok(settlement) => {
                crate::warm_pools_v2::commit_events::pool_claim_cleanup_settled(
                    payload,
                    origin,
                    &claim.debt_key,
                    &evidence_id,
                    &settlement,
                );
                if let Some(pool_id) = settlement.decremented_pool_id {
                    self.wake.warm_pool_committed(&pool_id);
                }
                PoolClaimCleanupOutcome::AlreadySettledInTx(settlement.disposition)
            }
            Err(WriterError::Mongo(_)) => PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable),
            Err(WriterError::Invalid(_)) => {
                PoolClaimCleanupOutcome::Permanent(AttemptError::InvalidPayload)
            }
            Err(
                WriterError::Superseded
                | WriterError::StaleFence
                | WriterError::Missing
                | WriterError::DuplicateConflict,
            ) => PoolClaimCleanupOutcome::AlreadySettledInTx(WriteDisposition::Superseded),
        }
    }
}

#[cfg(test)]
#[path = "pool_claim_cleanup_tests.rs"]
mod tests;
