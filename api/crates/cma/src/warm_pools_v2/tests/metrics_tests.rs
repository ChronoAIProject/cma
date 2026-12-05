//! G5: WP-2 transaction latency is recorded in buckets that resolve the 5 ms redline.
use std::time::Duration;

use metrics_exporter_prometheus::PrometheusBuilder;

use super::super::metrics::{configure_txn_buckets, timed_txn, txn};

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
