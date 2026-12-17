//! Storage transaction latency uses histogram buckets that resolve the 5 ms threshold.
use std::time::Duration;

use metrics_exporter_prometheus::PrometheusBuilder;

use super::super::metrics::{
    configure_txn_buckets, initialize, prepared_pass, prepared_read, timed_txn, txn,
    PreparedPassCause, LANE_RELEASE_STEPS, POOL_TARGET_STEPS,
};
use super::super::reconciler::PoolStep;
use super::super::release_controller::{AbortReason, LaneStep};

#[tokio::test]
async fn storage_transactions_record_latency_in_buckets_that_resolve_five_milliseconds() {
    let recorder = configure_txn_buckets(PrometheusBuilder::new())
        .unwrap()
        .build_recorder();
    let handle = recorder.handle();
    {
        let _local = metrics::set_default_local_recorder(&recorder);
        txn("select_guard", Duration::from_micros(1_500));
        txn("select_guard", Duration::from_millis(7));
        assert_eq!(timed_txn("commit_adopt", async { 42 }).await, 42);
    }
    let scrape = handle.render();
    for (le, count) in [("0.001", 0), ("0.002", 1), ("0.005", 1), ("0.0075", 2)] {
        let row =
            format!("cma_warm_pool_txn_seconds_bucket{{txn=\"select_guard\",le=\"{le}\"}} {count}");
        assert!(scrape.contains(&row), "{row}\n{scrape}");
    }
    assert!(scrape.contains("cma_warm_pool_txn_seconds_count{txn=\"select_guard\"} 2"));
    assert!(scrape.contains("cma_warm_pool_txn_seconds_count{txn=\"commit_adopt\"} 1"));
}

#[test]
fn every_monitored_controller_series_starts_at_zero_and_counts_actual_passes() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    {
        let _local = metrics::set_default_local_recorder(&recorder);
        initialize();
        prepared_pass(PreparedPassCause::Consumption);
        prepared_read(PreparedPassCause::Consumption);
        prepared_read(PreparedPassCause::Consumption);
    }
    let scrape = handle.render();
    for row in [
        "cma_warm_pool_candidate_timeout_total{lane=\"agent\"} 0",
        "cma_warm_pool_candidate_timeout_total{lane=\"machine\"} 0",
        "cma_warm_pool_controller_steps_total{controller=\"lane_release\",step=\"current\"} 0",
        "cma_warm_pool_controller_steps_total{controller=\"pool_target\",step=\"steady\"} 0",
        "cma_warm_pool_controller_steps_total{controller=\"prepared_buffer\",step=\"safety_tick\"} 0",
        "cma_warm_pool_controller_steps_total{controller=\"prepared_buffer\",step=\"consumption\"} 1",
        "cma_warm_pool_prepared_buffer_reads_total{cause=\"startup\"} 0",
        "cma_warm_pool_prepared_buffer_reads_total{cause=\"consumption\"} 2",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
    let steps = scrape
        .lines()
        .filter(|line| line.starts_with("cma_warm_pool_controller_steps_total{"))
        .count();
    assert_eq!(
        steps,
        LANE_RELEASE_STEPS.len() + POOL_TARGET_STEPS.len() + PreparedPassCause::ALL.len()
    );
}

#[test]
fn registered_step_labels_are_exactly_the_labels_steps_report() {
    let pool = "pool".to_owned();
    let lane = [
        LaneStep::Current,
        LaneStep::Unconfigured,
        LaneStep::Staged {
            pool_id: pool.clone(),
        },
        LaneStep::Waiting {
            pool_id: pool.clone(),
            ready: 0,
            target: 1,
        },
        LaneStep::Promoted {
            pool_id: pool.clone(),
            superseded_pool_id: None,
        },
        LaneStep::Aborted {
            pool_id: pool.clone(),
            reason: AbortReason::Expired,
        },
        LaneStep::Retargeted {
            pool_id: pool.clone(),
            target_replicas: 1,
        },
        LaneStep::Retiring { pool_id: pool },
        LaneStep::Lost,
    ];
    let reported: Vec<_> = lane.iter().map(LaneStep::label).collect();
    assert_eq!(reported, LANE_RELEASE_STEPS);
    let target = [
        PoolStep::Steady,
        PoolStep::Converged,
        PoolStep::Busy,
        PoolStep::Superseded,
        PoolStep::Failed(String::new()),
        PoolStep::Activated,
        PoolStep::Draining,
        PoolStep::Removing,
        PoolStep::Retired,
        PoolStep::WaitingUntil(0),
        PoolStep::IdleUntil(0),
        PoolStep::WaitingForClaims,
        PoolStep::WaitingForProvider,
        PoolStep::WaitingForMutation,
        PoolStep::Lost,
    ];
    let reported: Vec<_> = target.iter().map(PoolStep::label).collect();
    assert_eq!(reported, POOL_TARGET_STEPS);
}
