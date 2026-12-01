use std::time::Duration;

use layer2_core::{CompensationDebtKind, OutboxStatus};

use crate::store::outbox_debts::OutboxInventory;

const KINDS: [CompensationDebtKind; 3] = [
    CompensationDebtKind::CredentialRevoke,
    CompensationDebtKind::ChannelUnbind,
    CompensationDebtKind::HomeStorageRelease,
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
        let mut oldest = 0.0_f64;
        for status in UNSETTLED {
            let row = rows
                .iter()
                .find(|row| row.kind == kind && row.status == status);
            let count = row.map_or(0, |row| row.count) as f64;
            metrics::gauge!(
                "cma_outbox_unsettled_total",
                "kind" => kind.as_str(),
                "status" => status.as_str(),
            )
            .set(count);
            if status == OutboxStatus::Pending {
                metrics::gauge!("cma_outbox_pending_count", "kind" => kind.as_str()).set(count);
            }
            if let Some(row) = row {
                let age = sampled_at_ms
                    .saturating_sub(row.oldest_created_at_ms)
                    .max(0) as f64
                    / 1_000.0;
                oldest = oldest.max(age);
            }
        }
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

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod tests;
