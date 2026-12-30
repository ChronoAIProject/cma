use std::time::Duration;

use layer2_core::{CompensationDebtKind, OutboxStatus};

use crate::outbox_rules::outbox_remaining;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxInventory {
    pub kind: CompensationDebtKind,
    pub status: OutboxStatus,
    pub count: u64,
    pub oldest_created_at_ms: i64,
}

pub const INVENTORY_MAX_AGE: Duration = Duration::from_secs(5);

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
// formal: blocked — Layer2 status and kind, metrics exporter and f64 seconds | outbox_metrics::d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold
pub fn publish(rows: &[OutboxInventory], sampled_at_ms: i64, valid_until_ms: i64) {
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
            outbox_remaining(sampled_at_ms, row.oldest_created_at_ms) as f64 / 1_000.0
        });
        metrics::gauge!("cma_outbox_oldest_age_seconds", "kind" => kind.as_str()).set(oldest);
    }
    metrics::gauge!("cma_outbox_inventory_valid_until_timestamp_seconds")
        .set(valid_until_ms as f64 / 1_000.0);
}

// formal: blocked — Clear the metric gauges using the same exporter and labels | outbox_metrics::d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold
pub fn invalidate() {
    publish(&[], 0, 0);
}

// formal: blocked — Metrics histogram and time conversion | outbox_metrics::d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold
pub fn settled(kind: CompensationDebtKind, elapsed: Duration) {
    metrics::histogram!("cma_outbox_settlement_duration_seconds", "kind" => kind.as_str())
        .record(elapsed.as_secs_f64());
}

// formal: blocked — Emit the supplied settlement fields as structured tracing | outbox_worker::settles_only_the_current_claim
pub fn claim_completed(
    debt_key: &str,
    claim_revision: u64,
    started_at_ms: i64,
    finished_at_ms: i64,
    disposition: &impl std::fmt::Debug,
) {
    tracing::debug!(
        debt_key = %debt_key,
        claim_revision,
        started_at_ms,
        finished_at_ms,
        disposition = ?disposition,
        "Outbox claim completed"
    );
}

// formal: blocked — Increment the diagnostic counter for the supplied outcome | outbox_metrics::d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold
pub fn late_mint_watch_completed(outcome: &'static str) {
    metrics::counter!("cma_outbox_late_mint_watch_total", "outcome" => outcome).increment(1);
}
