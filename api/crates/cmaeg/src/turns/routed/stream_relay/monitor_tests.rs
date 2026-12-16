use super::*;
use crate::{
    delivery::sync::{SyncRegistry, Waiter},
    turns::routed::{delivery_tests::accepted, test_support::*, Phase},
};
use axum::response::{IntoResponse, Sse};
use serde_json::json;
use std::sync::atomic::Ordering;

async fn setup() -> (Setup, StreamMonitor, Waiter) {
    let waiters = Arc::new(SyncRegistry::default().with_instance("a".repeat(64)));
    let (id, waiter) = waiters.register().unwrap();
    let mut request = fixture::request(
        |value| {
            fixture::targets(value);
            value["reply"]["sinks"] = json!([{"type":"sync"}]);
        },
        fixture::custom(None),
    );
    fixture::rewrite_ref(&mut request, |event| {
        event.reply = ReplyAddress::Sync { waiter: id.clone() };
    });
    let setup = Setup::with_request(supported(), request).await;
    let monitor = StreamMonitor::new(
        setup.journal().clone(),
        CustomDelivery::new("https://gateway.example".into(), waiters),
    );
    (setup, monitor, waiter)
}

#[tokio::test]
async fn queued_and_long_running_work_have_no_short_total_stream_deadline() {
    let (setup, monitor, waiter) = setup().await;
    assert!(monitor
        .observe(&setup.plan, setup.target())
        .await
        .unwrap()
        .is_none());
    let _lease = accepted(&setup).await;
    assert!(monitor
        .observe(&setup.plan, setup.target())
        .await
        .unwrap()
        .is_none());
    setup
        .server
        .memory
        .clock
        .store(fixture::NOW + 600, Ordering::SeqCst);
    assert!(monitor
        .observe(&setup.plan, setup.target())
        .await
        .unwrap()
        .is_none());
    assert_eq!(monitor.custom.waiters.len(), 1);
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    drop(waiter);
}

#[tokio::test]
async fn original_ordinary_waiter_observes_durable_expiry_without_relay() {
    let (setup, monitor, waiter) = setup().await;
    let expiry = setup.target().launch.event.expires_at;
    setup.server.memory.clock.store(expiry, Ordering::SeqCst);
    assert!(
        monitor
            .observe(&setup.plan, setup.target())
            .await
            .unwrap()
            .is_none(),
        "the clock alone cannot establish a durable terminal result"
    );
    let mut lease = setup
        .journal()
        .claim(&setup.plan, setup.target(), "other-worker")
        .await
        .unwrap();
    assert!(matches!(
        setup.journal().expire_pending(&mut lease).await.unwrap(),
        Some(Phase::Refused { .. })
    ));
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    monitor.start(&setup.plan);
    let bytes = tokio::time::timeout(
        Duration::from_secs(3),
        axum::body::to_bytes(Sse::new(waiter.stream()).into_response().into_body(), 4096),
    )
    .await
    .unwrap()
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(text.matches("event: cmaeg.failed").count(), 1);
    assert!(text.contains("event_expired_before_start"));
    assert!(text.contains(setup.plan.identity.event_id.as_str()));
    assert!(setup.port.starts.lock().unwrap().is_empty());
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    assert!(monitor.custom.waiters.is_empty());
}

#[tokio::test]
async fn original_waiter_observes_remote_provider_refusal_before_start() {
    for (code, status) in [
        ("binding_not_found", 404),
        ("binding_resources_unavailable", 409),
        ("sandbox_funding_restricted", 402),
    ] {
        let (setup, monitor, _waiter) = setup().await;
        let mut lease = setup
            .journal()
            .claim(&setup.plan, setup.target(), "other-worker")
            .await
            .unwrap();
        setup
            .journal()
            .transition(&mut lease, Phase::Refused { code: code.into() })
            .await
            .unwrap();
        let writes = setup.server.memory.writes.load(Ordering::SeqCst);
        let problem = monitor
            .observe(&setup.plan, setup.target())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(problem.code, ProblemCode::ProviderRejected);
        assert_eq!(problem.status, status);
        assert_eq!(problem.detail.as_deref(), Some(code));
        assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    }
}

#[tokio::test]
async fn original_waiter_receives_durable_frozen_funding_refusal_once() {
    use crate::turns::routed::{
        adapter_test_server::HttpServer, provider_start_tests::funding_problem, DispatchOutcome,
        HttpExecutionPort,
    };

    let (setup, monitor, waiter) = setup().await;
    let http = HttpServer::start().await;
    {
        let mut server = http.memory.lock().unwrap();
        server.config.post_status = 402;
        server.config.post_error_body = Some(funding_problem().to_string());
    }
    let port = Arc::new(HttpExecutionPort::new(
        http.client(true, Duration::from_secs(2)),
        setup.port.clone(),
        setup.server.store(),
        setup.journal().clone(),
        setup.current.clone(),
    ));
    let dispatch = port.dispatcher();
    for worker in ["remote-provider", "remote-replay"] {
        let outcome = dispatch
            .dispatch(&setup.plan.identity, &setup.target().id, worker)
            .await
            .unwrap();
        assert!(
            matches!(outcome, DispatchOutcome::Terminal(Phase::Refused { code })
            if code == "sandbox_funding_restricted")
        );
    }
    let state = setup
        .journal()
        .read::<TargetState>(&setup.target().id)
        .await
        .unwrap()
        .unwrap()
        .0;
    assert!(state.body.is_some());
    let seen = http.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "POST");
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    monitor.start(&setup.plan);
    let bytes = tokio::time::timeout(
        Duration::from_secs(3),
        axum::body::to_bytes(Sse::new(waiter.stream()).into_response().into_body(), 4096),
    )
    .await
    .unwrap()
    .unwrap();
    let stream = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(stream.matches("event: cmaeg.failed").count(), 1);
    let data = stream
        .lines()
        .find_map(|line| line.strip_prefix("data:"))
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    assert_eq!(data["error"]["status"], 402);
    assert_eq!(data["error"]["detail"], "sandbox_funding_restricted");
    assert!(monitor.custom.waiters.is_empty());
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
}

#[tokio::test]
async fn failed_status_read_ends_with_uncertainty_without_rewriting_or_retrying_work() {
    let (setup, monitor, waiter) = setup().await;
    let _lease = accepted(&setup).await;
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    setup
        .server
        .memory
        .unavailable_reads
        .store(100, Ordering::SeqCst);
    monitor.start(&setup.plan);
    let bytes = tokio::time::timeout(
        Duration::from_secs(3),
        axum::body::to_bytes(Sse::new(waiter.stream()).into_response().into_body(), 4096),
    )
    .await
    .unwrap()
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(text.matches("event: cmaeg.failed").count(), 1);
    assert!(text.contains("sync_delivery_observation_unavailable"));
    assert!(!text.contains("event: cmaeg.completed"));
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    setup
        .server
        .memory
        .unavailable_reads
        .store(0, Ordering::SeqCst);
    let state = setup
        .journal()
        .read::<TargetState>(&setup.target().id)
        .await
        .unwrap()
        .unwrap()
        .0;
    assert!(matches!(state.phase, Phase::Accepted { .. }));
    assert!(monitor.custom.waiters.is_empty());
}

#[tokio::test]
async fn monitoring_is_limited_to_one_original_live_ordinary_waiter() {
    let (setup, monitor, waiter) = setup().await;
    let ReplyAddress::Sync { waiter: id } = &setup.target().launch.event.reply else {
        panic!("sync fixture");
    };
    assert!(monitor.custom.waiters.monitor(id));
    assert!(!monitor.custom.waiters.monitor(id));
    drop(waiter);
    assert!(!monitor.custom.waiters.monitor(id));
    let (media_id, _media) = monitor
        .custom
        .waiters
        .register_with_media_responses(true)
        .unwrap();
    assert!(!monitor.custom.waiters.monitor(&media_id));
}

#[tokio::test]
async fn durable_timeout_closes_original_waiter_without_changing_accepted_custody() {
    let (setup, monitor, waiter) = setup().await;
    let mut lease = accepted(&setup).await;
    let mut timed_out = lease.state.clone();
    timed_out.timed_out = true;
    setup.journal().commit(&mut lease, timed_out).await.unwrap();
    let phase = lease.state.phase.clone();
    let writes = setup.server.memory.writes.load(Ordering::SeqCst);
    monitor.start(&setup.plan);
    let bytes = tokio::time::timeout(
        Duration::from_secs(3),
        axum::body::to_bytes(Sse::new(waiter.stream()).into_response().into_body(), 4096),
    )
    .await
    .unwrap()
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(text.matches("event: cmaeg.failed").count(), 1);
    assert!(text.contains("turn_timeout"));
    assert!(!text.contains("event: cmaeg.completed"));
    assert!(monitor.custom.waiters.is_empty());
    assert_eq!(setup.server.memory.writes.load(Ordering::SeqCst), writes);
    let state = setup
        .journal()
        .read::<TargetState>(&setup.target().id)
        .await
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(state.phase, phase);
}

#[tokio::test]
async fn timeout_of_unknown_custody_does_not_publish_a_failure_to_the_waiter() {
    let (setup, monitor, waiter) = setup().await;
    *setup.port.next.lock().unwrap() = Some(crate::turns::routed::StartResult::Unknown);
    setup.dispatch().await.unwrap();
    let mut lease = setup
        .journal()
        .claim(&setup.plan, setup.target(), "timeout-observer")
        .await
        .unwrap();
    let mut timed_out = lease.state.clone();
    timed_out.timed_out = true;
    setup.journal().commit(&mut lease, timed_out).await.unwrap();
    assert!(monitor
        .observe(&setup.plan, setup.target())
        .await
        .unwrap()
        .is_none());
    assert_eq!(lease.state.phase, Phase::Unknown);
    assert_eq!(monitor.custom.waiters.len(), 1);
    drop(waiter);
}
