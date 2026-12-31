use std::time::Duration;

use layer2_core::{CompensationDebtKind, OutboxStatus};

use crate::store::outbox_debts::{ClaimToken, OutboxInventory, WriteDisposition};

pub(super) const INVENTORY_MAX_AGE: Duration = Duration::from_secs(5);

const KINDS: [CompensationDebtKind; 4] = [
    CompensationDebtKind::CredentialRevoke,
    CompensationDebtKind::ChannelUnbind,
    CompensationDebtKind::HomeStorageRelease,
    CompensationDebtKind::PoolClaimCleanup,
];
const UNSETTLED: [OutboxStatus; 3] = [
    OutboxStatus::GuardPending,
    OutboxStatus::Pending,
    OutboxStatus::DeadLetter,
];

/// The collector should use inventory only until this sample's deadline.
/// Expiry covers process stalls as well as routine scope changes.
pub(super) fn publish(rows: &[OutboxInventory], sampled_at_ms: i64, valid_until_ms: i64) {
    metrics::gauge!("cma_outbox_inventory_valid_until_timestamp_seconds").set(0.0);
    for kind in KINDS {
        let pending = rows
            .iter()
            .find(|row| row.kind == kind && row.status == OutboxStatus::Pending);
        for status in UNSETTLED {
            let row = rows
                .iter()
                .find(|row| row.kind == kind && row.status == status);
            metrics::gauge!(
                "cma_outbox_unsettled_total",
                "kind" => kind.as_str(),
                "status" => status.as_str(),
            )
            .set(row.map_or(0, |row| row.count) as f64);
        }
        metrics::gauge!("cma_outbox_pending_count", "kind" => kind.as_str())
            .set(pending.map_or(0, |row| row.count) as f64);
        let oldest = pending.map_or(0.0, |row| {
            sampled_at_ms
                .saturating_sub(row.oldest_created_at_ms)
                .max(0) as f64
                / 1_000.0
        });
        metrics::gauge!("cma_outbox_oldest_age_seconds", "kind" => kind.as_str()).set(oldest);
    }
    metrics::gauge!("cma_outbox_inventory_valid_until_timestamp_seconds")
        .set(valid_until_ms as f64 / 1_000.0);
}

pub(super) fn invalidate() {
    publish(&[], 0, 0);
}

pub(super) fn settled(kind: CompensationDebtKind, elapsed: Duration) {
    metrics::histogram!("cma_outbox_settlement_duration_seconds", "kind" => kind.as_str())
        .record(elapsed.as_secs_f64());
}

pub(super) fn claim_completed(
    claim: &ClaimToken,
    started_at_ms: i64,
    finished_at_ms: i64,
    disposition: &WriteDisposition,
) {
    tracing::debug!(
        debt_key = %claim.debt_key,
        claim_revision = claim.revision,
        started_at_ms,
        finished_at_ms,
        disposition = ?disposition,
        "Outbox claim completed"
    );
}

pub(super) fn late_mint_watch_completed(outcome: &'static str) {
    metrics::counter!("cma_outbox_late_mint_watch_total", "outcome" => outcome).increment(1);
}

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod tests;
