//! Publish pool claim cleanup only after the existing settlement transaction confirms it.

use crate::pool_cleanup::CleanupOutcome;
use crate::pool_cleanup_rules::{
    cleanup_settlement, CleanupCommit, CleanupSettlement, CleanupWriteFailure,
};

#[async_trait::async_trait]
pub trait CleanupSettlementPort: Send {
    type Disposition: Send;
    type Pool: Send;

    async fn commit(
        &mut self,
        evidence: &str,
    ) -> Result<CleanupCommit<Self::Disposition, Self::Pool>, CleanupWriteFailure>;

    fn committed(
        &self,
        evidence: &str,
        disposition: &Self::Disposition,
        decremented_pool: Option<&Self::Pool>,
    );

    fn wake(&self, pool: &Self::Pool);
}

// formal: blocked — Await the existing fenced transaction. cleanup_settlement selects whether to emit the receipt and wake the returned pool. | pool_cleanup::settlement_reports_only_the_committed_decrement
pub async fn settle_claim<P: CleanupSettlementPort>(
    port: &mut P,
    evidence: &str,
) -> CleanupOutcome<P::Disposition> {
    match cleanup_settlement(port.commit(evidence).await) {
        CleanupSettlement::Publish { disposition, pool } => {
            port.committed(evidence, &disposition, pool.as_ref());
            if let Some(pool) = pool {
                port.wake(&pool);
            }
            CleanupOutcome::Committed(disposition)
        }
        CleanupSettlement::Refuse(outcome) => outcome,
    }
}
