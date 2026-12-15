use super::*;

#[tokio::test]
async fn session_reserve_preserves_same_lane_serialization_and_fresh_identity() {
    let (fixture, handles, held) = busy_fixture(4).await;
    let busy = fixture.transport.endpoint(&handles[0]).await.unwrap();
    let mut waiting = Box::pin(
        RuntimeWorkloadClass::Control
            .scope(fixture.transport.control(&busy, &RequestFrame::Resources)),
    );
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 12);
    let endpoint = fixture.endpoint().await;
    challenge(
        &fixture,
        &endpoint,
        Ownership,
        RuntimeWorkloadClass::Continuity,
    )
    .await
    .unwrap()
    .recycle()
    .await
    .unwrap();
    let before = fixture.state.requests.lock().unwrap().len();
    fixture.state.restarted.store(true, Ordering::SeqCst);
    assert!(matches!(
        challenge(
            &fixture,
            &endpoint,
            Ownership,
            RuntimeWorkloadClass::Control
        )
        .await,
        Err(AdapterError::RuntimePodAuthorityLost)
    ));
    assert_eq!(
        fixture.state.requests.lock().unwrap().len(),
        before,
        "fresh Pod proof must precede reserved request bytes"
    );
    fixture.state.restarted.store(false, Ordering::SeqCst);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .unwrap()
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    assert_eq!(
        fixture.state.requests.lock().unwrap().len(),
        before + 1,
        "same-lane request sends once after checkout"
    );
    finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn session_reserve_reports_refusal_with_only_bounded_metric_labels() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let (fixture, handles, held) = busy_fixture(15).await;
    let endpoint = fixture.endpoint().await;
    assert_capacity(
        fixture
            .transport
            .native_slot(&endpoint)
            .await
            .err()
            .unwrap(),
        RuntimeWorkloadClass::Ordinary,
    );
    let text = metrics.render();
    assert!(text.contains("cma_adapter_runtime_refusals_total{kind=\"request\",class=\"ordinary\",reason=\"native_http_sessions\"} 1"));
    assert!(!text.contains("busy-0"));
    assert!(!text.contains("sandbox-reserved"));
    finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn session_reserve_protects_the_portforward_ownership_lane() {
    let fixture = Fixture::with_capacity(
        Mode::Persistent,
        NativeRuntimeTransport::KubernetesPortforward,
        RuntimeCapacityConfig {
            native_http_session_reserve: 15,
            request_reserve: 8,
            ..Default::default()
        },
    )
    .await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-forwarded", &"a".repeat(64))
        .await
        .unwrap();
    let ordinary = fixture.endpoint().await;
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let transport = fixture.transport.clone();
    let mut held = Requests::new();
    held.spawn(async move { transport.control(&ordinary, &RequestFrame::Resources).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.requests.lock().unwrap().len() != 1 {
            assert!(held.try_join_next().is_none());
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let endpoint = fixture.endpoint().await;
    assert_capacity(
        challenge(
            &fixture,
            &endpoint,
            Ownership,
            RuntimeWorkloadClass::Ordinary,
        )
        .await
        .err()
        .unwrap(),
        RuntimeWorkloadClass::Ordinary,
    );
    for class in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ] {
        let response = challenge(&fixture, &endpoint, Ownership, class)
            .await
            .unwrap();
        assert!(response.status.is_success());
        response.recycle().await.unwrap();
        assert!(held.try_join_next().is_none());
    }
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 2);
    finish(&fixture, vec![], held).await;
}
