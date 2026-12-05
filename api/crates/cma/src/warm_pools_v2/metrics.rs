//! Warm Pool v2 controller gauges, counters and storage transaction latency.
use std::future::Future;
use std::time::{Duration, Instant};

use layer2_core::warm_pool::{WarmPoolLane, WarmPoolStatus};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder};

use super::ports::{PoolObservation, PoolTargetRecord};

/// Latency of one WP-2 storage transaction, labelled by `txn` (the Txn P99 redlines).
pub(crate) const TXN_SECONDS: &str = "cma_warm_pool_txn_seconds";
/// Bounds that resolve the 5 ms Txn P99 redline; the shared request buckets start at 5 ms.
pub(crate) const TXN_BUCKETS: [f64; 13] = [
    0.0005, 0.001, 0.002, 0.003, 0.004, 0.005, 0.0075, 0.01, 0.025, 0.05, 0.1, 0.25, 1.,
];

/// Give the transaction histogram its sub-millisecond buckets.
pub(crate) fn configure_txn_buckets(
    builder: PrometheusBuilder,
) -> Result<PrometheusBuilder, String> {
    builder
        .set_buckets_for_metric(Matcher::Full(TXN_SECONDS.into()), &TXN_BUCKETS)
        .map_err(|error| error.to_string())
}

/// Record one storage transaction's latency without any identity label.
pub(crate) fn txn(name: &'static str, elapsed: Duration) {
    metrics::histogram!(TXN_SECONDS, "txn" => name).record(elapsed.as_secs_f64());
}

/// Await one storage transaction and record its latency whatever its outcome.
pub(crate) async fn timed_txn<F: Future>(name: &'static str, transaction: F) -> F::Output {
    let started = Instant::now();
    let output = transaction.await;
    txn(name, started.elapsed());
    output
}

/// Publish one owned target's capacity, claims and drain age.
pub(crate) fn record_target(
    record: &PoolTargetRecord,
    observation: Option<PoolObservation>,
    now_ms: i64,
) {
    let target = &record.target;
    let lane = target.lane().as_str();
    let mode = target.mode.as_str();
    let pool_id = target.pool_id.clone();
    let ready = observation.map_or(0, |observed| observed.ready_replicas);
    metrics::gauge!(
        "cma_warm_pool_ready_replicas",
        "lane" => lane,
        "mode" => mode,
        "pool_id" => pool_id.clone()
    )
    .set(f64::from(ready));
    metrics::gauge!(
        "cma_warm_pool_active_claims",
        "lane" => lane,
        "mode" => mode,
        "pool_id" => pool_id.clone()
    )
    .set(target.active_claims as f64);
    metrics::gauge!(
        "cma_warm_pool_draining_age_seconds",
        "lane" => lane,
        "mode" => mode,
        "pool_id" => pool_id
    )
    .set(draining_age_seconds(record, now_ms));
}

/// Seconds since a draining pool became eligible to retire, zero otherwise.
pub(crate) fn draining_age_seconds(record: &PoolTargetRecord, now_ms: i64) -> f64 {
    if record.target.status != WarmPoolStatus::Draining {
        return 0.0;
    }
    let since = record.target.retire_eligible_after_ms.unwrap_or(now_ms);
    now_ms.saturating_sub(since).max(0) as f64 / 1_000.0
}

pub(crate) fn candidate_timeout(lane: WarmPoolLane) {
    metrics::counter!("cma_warm_pool_candidate_timeout_total", "lane" => lane.as_str())
        .increment(1);
}

/// Count one controller pass outcome without carrying any identity.
pub(crate) fn controller_step(controller: &'static str, step: &'static str) {
    metrics::counter!(
        "cma_warm_pool_controller_steps_total",
        "controller" => controller,
        "step" => step
    )
    .increment(1);
}
