use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use cma_agent_manager::{
    health::{build_info_router, BuildInfo},
    telemetry::{
        process_memory::{LiveProcessMemoryProbe, ProcStatusMemory, ProcessMemoryProbe},
        task_cohort::Cache,
    },
    worker_supervision::Activity,
};
use serde_json::json;
use std::time::Duration;
use tower::ServiceExt;

#[tokio::test]
async fn build_info_wire_boundaries() {
    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
    for (version, sha, expected_status, expected_body) in [
        (
            Some("git-0123456789ab"),
            Some(SHA),
            200,
            json!({"version":"git-0123456789ab","source_sha":SHA}),
        ),
        (
            Some("v01.002.3--+Build.2"),
            Some(SHA),
            200,
            json!({"version":"v01.002.3--+Build.2","source_sha":SHA}),
        ),
        (Some("git-0123456789ac"), Some(SHA), 503, json!(null)),
        (Some("1.2.3.4"), Some(SHA), 503, json!(null)),
        (Some("1..3"), Some(SHA), 503, json!(null)),
        (Some("1.2.3+valid+extra"), Some(SHA), 503, json!(null)),
        (Some("1.2.3-"), Some(SHA), 503, json!(null)),
        (
            Some("1.2.3"),
            Some("0000000000000000000000000000000000000000"),
            503,
            json!(null),
        ),
        (
            Some("1.2.3"),
            Some("0123456789Abcdef0123456789abcdef01234567"),
            503,
            json!(null),
        ),
        (None, Some(SHA), 503, json!(null)),
        (Some("1.2.3"), None, 503, json!(null)),
    ] {
        let response = build_info_router(BuildInfo::from_stamp(version, sha))
            .oneshot(
                Request::get("/api/v1/build-info")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected_status, "{version:?}");
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            expected_body
        );
    }
}

#[tokio::test(start_paused = true)]
async fn waiting_status_tracks_the_first_turn() {
    let activity = Activity::new("boundary_worker", true);
    activity.waiting(Duration::from_secs(1), "timer");
    let waiting = activity.snapshot();
    assert_eq!(waiting.state, "starting");
    assert!(!waiting.available());
    activity.scheduled();
    assert_eq!(activity.snapshot().state, "starting");
    activity.waiting(Duration::from_secs(1), "timer");
    let waiting = activity.snapshot();
    assert_eq!(waiting.state, "running");
    assert!(waiting.available());
    let wire = serde_json::to_value(waiting).unwrap();
    assert_eq!(wire["waiting"], "timer");
    assert_eq!(wire["phase"], "scheduling");
    assert_eq!(wire["expected_wake_in_ms"], 1000);
}

#[test]
fn process_snapshot_reports_coherent_commit() {
    let snapshot = LiveProcessMemoryProbe.snapshot();
    assert!(snapshot.allocator.peak_commit_bytes >= snapshot.allocator.current_commit_bytes);
    if std::env::consts::OS == "linux" {
        let memory = snapshot.proc_status;
        assert!(memory.threads.is_some_and(|threads| threads >= 1));
        assert!(memory.rss_bytes.is_some_and(|bytes| bytes % 1024 == 0));
    } else {
        assert_eq!(snapshot.proc_status, ProcStatusMemory::default());
    }
}

#[test]
fn cohort_labels_use_only_the_exact_fixed_reason() {
    let cache = Cache::default();
    assert_eq!(cache.render(), "");
    cache.initialize();
    cache.update(Ok(
        "cma_task_cohort_accepted_tasks{window=\"release\"} 7\n".into()
    ));
    cache.update(Err("timeout"));
    let rendered = cache.render();
    assert!(rendered
        .contains("cma_task_cohort_sample_error{window=\"release\",reason=\"timeout\"} 1\n"));
    assert!(
        rendered.contains("cma_task_cohort_sample_error{window=\"release\",reason=\"budget\"} 0\n")
    );
    assert!(rendered.contains("cma_task_cohort_accepted_tasks{window=\"release\"} 7\n"));
    cache.update(Err("TIMEOUT"));
    let rendered = cache.render();
    assert!(rendered
        .contains("cma_task_cohort_sample_error{window=\"release\",reason=\"timeout\"} 0\n"));
    assert!(!rendered.contains("TIMEOUT"));
}

#[tokio::test(start_paused = true)]
async fn worker_catalog_and_idle_ticker_keep_their_defaults() {
    use cma_agent_manager::worker_supervision::{idle_discovery_ticker, Workers};
    use tokio::time::Instant;

    let workers = Workers::new();
    assert_eq!(
        workers
            .snapshot()
            .iter()
            .map(|worker| (worker.worker, worker.required))
            .collect::<Vec<_>>(),
        [
            ("launches", true),
            ("agent_commands", true),
            ("sandbox_commands", true),
            ("agents", true),
            ("sandboxes", true),
            ("sandbox_retirement_wakes", false),
            ("outbox", false),
            ("runtime_switch_refresh", false),
            ("runtime_switch_activity", false),
            ("workspaces", true),
            ("sandbox_reconciliation", true),
            ("agent_capacity_recovery", true),
            ("agent_stale_turn_reconciliation", false),
            ("agent_turn_timeout", true),
        ]
    );
    assert!(workers
        .get("agents")
        .shares_state_with(&workers.get("agents")));
    assert!(!workers
        .get("agents")
        .shares_state_with(&workers.get("sandboxes")));
    let activity = workers.get("agents");
    let guard = activity.reconciliation();
    assert_eq!(
        serde_json::to_value(activity.snapshot()).unwrap()["reconciliation_age_ms"],
        0
    );
    drop(guard);
    assert!(serde_json::to_value(activity.snapshot()).unwrap()["reconciliation_age_ms"].is_null());

    let mut ticker = idle_discovery_ticker();
    let before = Instant::now();
    assert_eq!(ticker.tick().await - before, Duration::from_secs(5));
    assert_eq!(ticker.tick().await - before, Duration::from_secs(10));
}

#[test]
fn histogram_buckets_keep_the_observation_thresholds() {
    use cma_agent_manager::telemetry::histograms::configure;
    use metrics_exporter_prometheus::PrometheusBuilder;

    let recorder = configure(PrometheusBuilder::new())
        .unwrap()
        .build_recorder();
    metrics::with_local_recorder(&recorder, || {
        metrics::histogram!("cma_agent_output_mongo_commands").record(3.0);
    });
    let rendered = recorder.handle().render();
    assert!(rendered.contains("cma_agent_output_mongo_commands_bucket{le=\"2\"} 0\n"));
    assert!(rendered.contains("cma_agent_output_mongo_commands_bucket{le=\"4\"} 1\n"));
}
