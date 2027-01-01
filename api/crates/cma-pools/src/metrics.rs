//! Warm Pool v2 controller gauges, counters and storage transaction latency.
use std::future::Future;
use std::time::{Duration, Instant};

use metrics_exporter_prometheus::{Matcher, PrometheusBuilder};

use crate::{
    metrics_policy::{draining_age_ms, observed_ready_replicas},
    warm_pool::{WarmPoolLane, WarmPoolTarget},
    PreparedPassCause,
};

/// Storage transaction latency, measured separately for each `txn` label.
const TXN_SECONDS: &str = "cma_warm_pool_txn_seconds";
/// Bounds that resolve the 5 ms Txn P99 redline; the shared request buckets start at 5 ms.
const TXN_BUCKETS: [f64; 13] = [
    0.0005, 0.001, 0.002, 0.003, 0.004, 0.005, 0.0075, 0.01, 0.025, 0.05, 0.1, 0.25, 1.,
];

/// Give the transaction histogram its sub-millisecond buckets.
// formal: no decision — Pass the fixed histogram name and exact bucket bounds to the recorder builder.
pub fn configure_txn_buckets(
    builder: PrometheusBuilder,
) -> Result<PrometheusBuilder, String> {
    builder
        .set_buckets_for_metric(Matcher::Full(TXN_SECONDS.into()), &TXN_BUCKETS)
        .map_err(|error| error.to_string())
}

/// Record one storage transaction's latency without any identity label.
// formal: no decision — Forward the supplied transaction name and duration to the histogram.
pub fn txn(name: &'static str, elapsed: Duration) {
    metrics::histogram!(TXN_SECONDS, "txn" => name).record(elapsed.as_secs_f64());
}

/// Await one storage transaction and record its latency whatever its outcome.
// formal: no decision — Await the original transaction, report its elapsed seconds and return its exact output.
pub async fn timed_txn<F: Future>(name: &'static str, transaction: F) -> F::Output {
    let started = Instant::now();
    let output = transaction.await;
    txn(name, started.elapsed());
    output
}

/// Publish one owned target's capacity, claims and drain age.
// formal: blocked — Record the exact target series and checked values. | metrics gauges and floating point | observed_ready_replicas and draining_age_ms calculate the reported values. | metrics::tests::target_gauges_keep_their_values_and_labels
pub fn record_target(
    target: &WarmPoolTarget,
    ready_replicas: Option<u32>,
    now_ms: i64,
) {
    let lane = target.lane().as_str();
    let mode = target.mode.as_str();
    let pool_id = target.pool_id.clone();
    let ready = observed_ready_replicas(ready_replicas);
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
    .set(
        draining_age_ms(target.status, target.retire_eligible_after_ms, now_ms) as f64 / 1_000.0,
    );
}

const CANDIDATE_TIMEOUTS: &str = "cma_warm_pool_candidate_timeout_total";
const CONTROLLER_STEPS: &str = "cma_warm_pool_controller_steps_total";
const PREPARED_READS: &str = "cma_warm_pool_prepared_buffer_reads_total";
const PREPARED_BUFFER: &str = "prepared_buffer";

/// Every `LaneStep` label, registered at zero on startup.
pub const LANE_RELEASE_STEPS: [&str; 9] = [
    "current",
    "unconfigured",
    "staged",
    "waiting",
    "promoted",
    "aborted",
    "retargeted",
    "retiring",
    "lost",
];

/// Every `PoolStep` label, registered at zero on startup.
pub const POOL_TARGET_STEPS: [&str; 15] = [
    "steady",
    "converged",
    "busy",
    "superseded",
    "failed",
    "activated",
    "draining",
    "removing",
    "retired",
    "waiting_cooldown",
    "idle_ttl",
    "waiting_claims",
    "waiting_provider",
    "waiting_mutation",
    "lost",
];

/// Every storage transaction `txn` label, pre-registered at zero on startup
/// so every AM replica exports `cma_warm_pool_txn_seconds_bucket` before its
/// first transaction.
const TXN_NAMES: [&str; 12] = [
    "select_guard",
    "commit_adopt",
    "activate_cleanup",
    "ensure_cold",
    "stage_candidate",
    "promote",
    "abort_candidate",
    "retarget_default",
    "take_pool_op",
    "transition_pool",
    "record_reconcile",
    "admin_admit",
];

/// Register every monitored controller series at zero before the first
/// scrape, so a member without owned work still reports a measured zero.
// formal: blocked — Register each fixed histogram and controller series at zero. | Prometheus recorder and metric handles | The registered names and causes come from the fixed arrays and original enum labels. | metrics::tests::initialize_preregisters_txn_histogram_buckets_at_zero_before_first_txn
pub fn initialize() {
    metrics::describe_histogram!(
        TXN_SECONDS,
        metrics::Unit::Seconds,
        "Warm Pool v2 storage transaction latency by transaction name"
    );
    for name in TXN_NAMES {
        let _ = metrics::histogram!(TXN_SECONDS, "txn" => name);
    }
    for lane in WarmPoolLane::ALL {
        metrics::counter!(CANDIDATE_TIMEOUTS, "lane" => lane.as_str()).increment(0);
    }
    let steps = LANE_RELEASE_STEPS
        .into_iter()
        .map(|step| ("lane_release", step))
        .chain(
            POOL_TARGET_STEPS
                .into_iter()
                .map(|step| ("pool_target", step)),
        )
        .chain(
            PreparedPassCause::ALL
                .into_iter()
                .map(|cause| (PREPARED_BUFFER, cause.as_str())),
        );
    for (controller, step) in steps {
        metrics::counter!(CONTROLLER_STEPS, "controller" => controller, "step" => step)
            .increment(0);
    }
    for cause in PreparedPassCause::ALL {
        metrics::counter!(PREPARED_READS, "cause" => cause.as_str()).increment(0);
    }
}

/// Count one candidate that a winning expiry abort withdrew from its lane.
// formal: no decision — Increment the supplied lane's timeout counter once.
pub fn candidate_timeout(lane: WarmPoolLane) {
    metrics::counter!(CANDIDATE_TIMEOUTS, "lane" => lane.as_str()).increment(1);
}

/// Count one controller pass outcome without carrying any identity.
// formal: no decision — Increment the unchanged controller and step labels once.
pub fn controller_step(controller: &'static str, step: &'static str) {
    metrics::counter!(CONTROLLER_STEPS, "controller" => controller, "step" => step).increment(1);
}

/// Count one PreparedBuffer pass at its entry.
// formal: no decision — Forward the exact cause label under the prepared buffer controller.
pub fn prepared_pass(cause: PreparedPassCause) {
    controller_step(PREPARED_BUFFER, cause.as_str());
}

/// Count one PreparedBuffer reservation query, attributed to its pass. The
/// pass's lane-release read is not a reservation read and is not counted.
// formal: no decision — Increment the exact cause label's reservation read counter once.
pub fn prepared_read(cause: PreparedPassCause) {
    metrics::counter!(PREPARED_READS, "cause" => cause.as_str()).increment(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_preregisters_txn_histogram_buckets_at_zero_before_first_txn() {
        let recorder = configure_txn_buckets(PrometheusBuilder::new())
            .unwrap()
            .build_recorder();
        let handle = recorder.handle();
        {
            let _local = metrics::set_default_local_recorder(&recorder);
            initialize();
        }
        let scrape = handle.render();
        for name in ["select_guard", "commit_adopt", "promote"] {
            let bucket =
                format!("cma_warm_pool_txn_seconds_bucket{{txn=\"{name}\",le=\"0.005\"}} 0");
            let count = format!("cma_warm_pool_txn_seconds_count{{txn=\"{name}\"}} 0");
            assert!(scrape.contains(&bucket), "missing {bucket}\n{scrape}");
            assert!(scrape.contains(&count), "missing {count}\n{scrape}");
        }
    }

    #[test]
    fn target_gauges_keep_their_values_and_labels() {
        use crate::warm_pool::{WarmPoolMode, WarmPoolStatus};

        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _local = metrics::set_default_local_recorder(&recorder);
        let mut target = WarmPoolTarget {
            pool_id: "pool-a".to_owned(),
            shard_id: 0,
            lane_machine: true,
            mode: WarmPoolMode::OnDemandCold,
            status: WarmPoolStatus::Draining,
            isolation_profile_sha256: "0".repeat(64),
            target_replicas: 0,
            operator_replicas: None,
            active_claims: 2,
            release_seq: 0,
            retire_eligible_after_ms: Some(200),
            last_detached_at_ms: 0,
            idle_ttl_ms: None,
            op_lease: None,
        };

        record_target(&target, Some(3), 1_450);
        let scrape = handle.render();
        for (name, value) in [
            ("cma_warm_pool_ready_replicas", "3"),
            ("cma_warm_pool_active_claims", "2"),
            ("cma_warm_pool_draining_age_seconds", "1.25"),
        ] {
            let series = scrape.lines().find(|line| line.starts_with(&format!("{name}{{"))).unwrap();
            assert_eq!(series.split_whitespace().last(), Some(value));
            for label in [r#"lane="machine""#, r#"mode="on_demand_cold""#, r#"pool_id="pool-a""#] {
                assert!(series.contains(label), "{series}");
            }
        }

        target.status = WarmPoolStatus::Active;
        record_target(&target, None, 1_450);
        let scrape = handle.render();
        for name in ["cma_warm_pool_ready_replicas", "cma_warm_pool_draining_age_seconds"] {
            let series = scrape.lines().find(|line| line.starts_with(&format!("{name}{{"))).unwrap();
            assert_eq!(series.split_whitespace().last(), Some("0"));
        }
    }
}
