use super::*;
use cma_sandbox_ops::outbox_metrics::OutboxInventory;
use layer2_core::{CompensationDebtKind, OutboxStatus};
use std::time::Duration;

#[test]
fn d4_outbox_metrics_emit_bounded_labels_and_300_second_threshold() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new()
        .set_buckets(&[0.1, 1.0])
        .unwrap()
        .build_recorder();
    let handle = recorder.handle();
    let kind = CompensationDebtKind::CredentialRevoke;
    let mut rows = Vec::new();
    for (status, count, created) in [
        (OutboxStatus::GuardPending, 1, 1_000),
        (OutboxStatus::Pending, 3, 10_000),
        (OutboxStatus::DeadLetter, 2, 2_000),
        (OutboxStatus::Settled, 99, 0),
    ] {
        rows.push(OutboxInventory {
            kind,
            status,
            count,
            oldest_created_at_ms: created,
        });
    }
    metrics::with_local_recorder(&recorder, || {
        publish(&rows, 310_000, 315_000);
        settled(kind, Duration::from_millis(250));
    });
    let scrape = handle.render();
    assert!(scrape.contains("cma_outbox_pending_count{kind=\"credential_revoke\"} 3"));
    assert!(scrape.contains("cma_outbox_pending_count{kind=\"pool_claim_cleanup\"} 0"));
    assert!(scrape.contains("cma_outbox_oldest_age_seconds{kind=\"credential_revoke\"} 300"));
    assert!(scrape.contains("cma_outbox_inventory_valid_until_timestamp_seconds 315"));
    assert!(scrape.lines().any(|row| {
        row.starts_with("cma_outbox_unsettled_total{")
            && row.contains("kind=\"credential_revoke\"")
            && row.contains("status=\"dead_letter\"")
            && row.ends_with(" 2")
    }));
    assert!(!scrape.contains("status=\"settled\""));
    assert!(scrape
        .contains("cma_outbox_settlement_duration_seconds_count{kind=\"credential_revoke\"} 1"));
    assert_eq!(
        scrape
            .lines()
            .filter(|row| row.starts_with("cma_outbox_unsettled_total{"))
            .count(),
        4 * 3
    );

    metrics::with_local_recorder(&recorder, || publish(&rows, 310_001, 315_001));
    assert!(handle
        .render()
        .contains("cma_outbox_oldest_age_seconds{kind=\"credential_revoke\"} 300.001"));
    metrics::with_local_recorder(&recorder, invalidate);
    let scrape = handle.render();
    assert!(scrape.contains("cma_outbox_inventory_valid_until_timestamp_seconds 0"));
    assert!(scrape.contains("cma_outbox_oldest_age_seconds{kind=\"credential_revoke\"} 0"));
}
