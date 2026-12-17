#[path = "fake_cma.rs"]
#[allow(dead_code)]
mod fake_cma;
#[path = "fake_provider.rs"]
mod fake_provider;
#[path = "support/turn_metrics.rs"]
mod observations;
#[path = "turns/preparation_support.rs"]
#[allow(dead_code)]
mod preparation_support;
#[path = "support/routed_harness.rs"]
#[allow(dead_code)]
mod routed_harness;
#[path = "turns/support.rs"]
#[allow(dead_code)]
mod support;

use cmaeg::ingress::launch::TurnLauncher;
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};
use support::Fixture;
#[derive(Clone)]
struct Capture(Arc<Mutex<Vec<u8>>>);
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn socket_metric_is_under_twenty_ms_and_logs_no_secrets() {
    let metrics = cmaeg::telemetry::install().unwrap();
    let capture = Capture(Default::default());
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    // Initialize the process-global metrics/tracing callsites outside the
    // measured turn, using a different provider, transport and metric label.
    // The fixture measured below still makes its first Responses connection.
    prime_instrumentation(&metrics).await;
    let baseline = metrics.render();
    capture.0.lock().unwrap().clear();
    let snapshot_gate = Arc::new(tokio::sync::Semaphore::new(0));
    let mut fixture = ready_fixture_with(fake_provider::FakeProviderConfig {
        snapshot_gate: Some(snapshot_gate.clone()),
        ..Default::default()
    })
    .await;
    assert!(fixture.fake.log().is_empty());
    let mut request = fixture.request("metric");
    let request_span = tracing::info_span!(
        "cmaeg.request",
        request_id = "metric-request",
        route = "/v1/channels/{channel_id}/events"
    );
    let timing = request_span.in_scope(|| cmaeg::telemetry::timing::IngressTiming::new("custom"));
    timing.received();
    request.timing = Some(timing.clone());
    let reference = request.event_ref.as_str().to_owned();
    assert!(matches!(
        fixture.runner.launch(request).await,
        cmaeg::ingress::launch::LaunchOutcome::Admitted { .. }
    ));
    // Settlement polling decrypts the entire journal. Start it only after
    // the measured write, so test observation cannot compete with dispatch.
    fixture.wait_for_posts(1).await;
    observations::wait_for_sample(
        &metrics,
        "cmaeg_provider_accept_seconds_count",
        &[("provider", "cma_codex")],
        2.,
    )
    .await;
    assert_eq!(
        observations::sample(&metrics.render(), "cmaeg_turns_inflight", &[]),
        1.
    );
    assert_eq!(
        observations::sample(
            &metrics.render(),
            "cmaeg_turn_duration_seconds_count",
            &[("provider", "cma_codex"), ("outcome", "completed")]
        ),
        1.
    );
    snapshot_gate.add_permits(1);
    let states = fixture.terminal().await.states;
    assert_eq!(states.len(), 1);
    assert_eq!(states[0]["phase"]["state"], "completed");
    observations::finalized(&metrics, 2.).await;
    let measured = metrics.render();
    for (name, labels) in [
        (
            "cmaeg_provider_accept_seconds_count",
            vec![("provider", "cma_codex")],
        ),
        (
            "cmaeg_turn_duration_seconds_count",
            vec![("provider", "cma_codex"), ("outcome", "completed")],
        ),
    ] {
        assert_eq!(
            observations::sample(&measured, name, &labels)
                - observations::sample(&baseline, name, &labels),
            1.,
            "{name}"
        );
    }
    assert!(
        !timing.header().contains("not_written"),
        "the real provider socket wrote the request"
    );
    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert_eq!(
        logs.lines()
            .filter(|line| line.contains("provider accepted turn"))
            .count(),
        1
    );
    let scrape = metrics.render();
    let line = scrape
        .lines()
        .find(|line| {
            line.starts_with("cmaeg_ingress_to_provider_seconds_sum{")
                && line.contains("source=\"custom\"")
        })
        .unwrap();
    let seconds: f64 = line.split_whitespace().last().unwrap().parse().unwrap();
    let writes: Vec<_> = logs
        .lines()
        .filter(|line| line.contains("ingress socket write"))
        .collect();
    assert_eq!(writes.len(), 1);
    let write = writes[0];
    assert!(write.contains("metric-request"));
    assert!(write.contains("/v1/channels/{channel_id}/events"));
    assert!(write.contains("cold=false"));
    assert!(write.contains("media=\"none\""), "{write}");
    let logged_ms: f64 = write
        .split("ingress_to_provider_ms=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!((logged_ms - seconds * 1000.0).abs() < 1e-9);
    eprintln!("ingress_to_provider_ms={logged_ms:.3}");
    assert!(seconds < 0.020, "{logs}");
    let reads: Vec<_> = fixture
        .fake
        .log()
        .into_iter()
        .filter(|call| call.method == "GET")
        .collect();
    assert_eq!(
        reads
            .iter()
            .map(|call| call.path.as_str())
            .collect::<Vec<_>>(),
        [
            "/api/v2/responses/resp_fake",
            "/api/v2/responses/resp_fake/events"
        ]
    );
    assert!(reads
        .iter()
        .all(|call| call.authorization.as_deref() == Some("Bearer runtime-test-provider-bearer")));
    assert!(!logs.contains(&reference));
    assert!(!logs.contains("runtime-test-provider-bearer"));
    assert!(fixture.readiness.report().ready);
    assert!(
        fixture
            .tracker
            .drain(std::time::Instant::now() + std::time::Duration::from_secs(1))
            .await
    );
    assert!(!timing.header().contains("not_written"));
    let scrape = metrics.render();
    assert!(
        scrape.lines().any(
            |line| line.starts_with("cmaeg_ingress_to_provider_seconds_count{")
                && line.contains("source=\"custom\"")
                && line.contains("media=\"none\"")
                && line.ends_with(" 1")
        ),
        "{scrape}"
    );
    assert!(scrape.contains("cmaeg_turns_inflight 0"));
    assert_provider_calls(&fixture);
    fixture.fake.close().await;
    observations::media_scenarios(&metrics).await;
    observations::failure_scenario(&metrics).await;
}

/// Establish HTTP-server readiness without touching the measured Responses
/// transport. Agent-card discovery uses its own reqwest connection and does not
/// record a Responses POST or prefill the runner's pool.
async fn ready_fixture() -> Fixture {
    ready_fixture_with(Default::default()).await
}
async fn ready_fixture_with(config: fake_provider::FakeProviderConfig) -> Fixture {
    let fixture = Fixture::new(config, Default::default(), 4).await;
    let records = &fixture.routed_deps.records;
    let url = records
        .record_url("00000000-0000-4000-8000-000000000001")
        .unwrap();
    assert!(matches!(
        records.get(url.as_str()).await,
        Err(cmaeg::records::RecordError::NotFound)
    ));
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while fixture.cma.lists.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("initial recovery scan reached the record server");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let response = client
        .get(format!(
            "{}/.well-known/agent-card.json",
            fixture.fake.base_url()
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let card: serde_json::Value = response.json().await.unwrap();
    assert_eq!(card["name"], "fake");
    fixture
}

async fn prime_instrumentation(metrics: &metrics_exporter_prometheus::PrometheusHandle) {
    let mut fixture = ready_fixture().await;
    let mut request = fixture.request("instrumentation-startup");
    let timing = cmaeg::telemetry::timing::IngressTiming::new("fixture_startup");
    timing.received();
    request.timing = Some(timing);
    assert!(matches!(
        fixture.runner.launch(request).await,
        cmaeg::ingress::launch::LaunchOutcome::Admitted { .. }
    ));
    let states = fixture.terminal().await.states;
    assert_eq!(states.len(), 1);
    assert_eq!(states[0]["phase"]["state"], "completed");
    observations::finalized(metrics, 1.).await;
    assert!(
        fixture
            .tracker
            .drain(std::time::Instant::now() + std::time::Duration::from_secs(1))
            .await
    );
    assert_provider_calls(&fixture);
    fixture.fake.close().await;
}

fn assert_provider_calls(fixture: &Fixture) {
    let calls = fixture.fake.requests();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].method, "PUT");
    assert!(calls[0].path.contains("/conversations/"));
    assert_eq!(calls[1].method, "POST");
    assert_eq!(calls[1].path, "/api/v2/responses");
    assert!(calls
        .iter()
        .all(|call| call.authorization.as_deref() == Some("Bearer runtime-test-provider-bearer")));
    let body: serde_json::Value = serde_json::from_str(&calls[1].body).unwrap();
    let reference = body["event_context"]["event_ref"].as_str().unwrap();
    // The sealed pointer and activity attestation exceed the metadata slot;
    // event_context carries them directly, without a context-lookup hop.
    assert!(reference.len() > 512);
    assert!(body["metadata"].get("cmaeg.event_ref").is_none());
    let reference: cmaeg_core::seal::EventRef = reference.parse().unwrap();
    let event = reference
        .open(
            &fixture.keys,
            time::OffsetDateTime::now_utc().unix_timestamp(),
        )
        .unwrap()
        .payload;
    let activity = serde_json::from_value(body["event_context"]["activity"].clone()).unwrap();
    assert!(event.verifies_activity(&activity));
}
