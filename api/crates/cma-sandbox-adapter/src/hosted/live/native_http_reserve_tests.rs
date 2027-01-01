use crate::agent_sandbox::native::RuntimeWorkloadScope;
use super::*;
use crate::agent_sandbox::native::RuntimeCapacityConfig;
use crate::owner_protocol::{test_support::TestAuthority, TransportAuthority};
use native_pool::NativeHttpLane::{Control, Ownership};

pub(super) type Requests = tokio::task::JoinSet<crate::Result<ResponseFrame>>;

pub(super) async fn busy_fixture(reserve: usize) -> (Fixture, Vec<RuntimeHandle>, Requests) {
    let ordinary_limit =
        native_pool::MAX_HTTP_SESSIONS - native_pool::session::effective_session_reserve(reserve);
    busy_fixture_with_total(reserve, ordinary_limit).await
}

async fn busy_fixture_with_total(
    reserve: usize,
    total_live: usize,
) -> (Fixture, Vec<RuntimeHandle>, Requests) {
    let fixture = Fixture::with_capacity(
        Mode::Persistent,
        NativeRuntimeTransport::KubernetesExec,
        RuntimeCapacityConfig {
            request_reserve: 8,
            native_http_session_reserve: reserve,
            ..Default::default()
        },
    )
    .await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-reserved", &"a".repeat(64))
        .await
        .unwrap();
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut held = Requests::new();
    let mut handles = Vec::new();
    let effective_reserve = native_pool::session::effective_session_reserve(reserve);
    let ordinary_limit = native_pool::MAX_HTTP_SESSIONS - effective_reserve;
    for index in 0..total_live {
        let name = format!("busy-{index}");
        let handle = RuntimeHandle::new(format!("agent-sandbox:{name}:{}", sandbox_uid(&name)));
        fixture
            .state
            .runtimes
            .lock()
            .unwrap()
            .insert(name.clone(), client.control_token(&name));
        fixture
            .transport
            .bind_native_runtime(&handle, &format!("sandbox-{index}"), &"a".repeat(64))
            .await
            .unwrap();
        let endpoint = fixture.transport.endpoint(&handle).await.unwrap();
        let transport = fixture.transport.clone();
        if index < ordinary_limit {
            held.spawn(async move { transport.control(&endpoint, &RequestFrame::Resources).await });
        } else {
            held.spawn(async move {
                RuntimeWorkloadClass::Continuity
                    .scope(transport.control(&endpoint, &RequestFrame::Resources))
                    .await
            });
        }
        handles.push(handle);
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.requests.lock().unwrap().len() != total_live
            || fixture.state.active.load(Ordering::SeqCst) != total_live
        {
            assert!(
                held.try_join_next().is_none(),
                "busy request ended before release"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("live HTTP requests reached the fixture");
    assert_eq!(
        fixture.transport.state.lock().await.native_http.len(),
        total_live
    );
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        32 - total_live
    );
    (fixture, handles, held)
}

pub(super) async fn finish(fixture: &Fixture, handles: Vec<RuntimeHandle>, mut held: Requests) {
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    while let Some(result) = held.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    for handle in handles {
        fixture.transport.retire(&handle).await.unwrap();
    }
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

fn assert_capacity(error: AdapterError, class: RuntimeWorkloadClass) {
    let AdapterError::RuntimeCapacity(failure) = error else {
        panic!("expected typed native capacity refusal, got {error:?}");
    };
    assert_eq!(failure.reason, RuntimeCapacityReason::NativeHttpSessions);
    assert_eq!(failure.class, class);
    assert_eq!(failure.kind, RuntimePermitKind::Request);
    assert_eq!(failure.code(), "runtime_request_capacity_exhausted");
}

pub(super) async fn challenge(
    fixture: &Fixture,
    endpoint: &RuntimeEndpoint,
    lane: native_pool::NativeHttpLane,
    class: RuntimeWorkloadClass,
) -> crate::Result<NativeHttpResponse> {
    class
        .scope(
            fixture.transport.native_http_for(
                endpoint,
                http::Method::POST,
                endpoint
                    .control()
                    .unwrap()
                    .join("/runtime/agents/agent-1/manager-ownership/challenge")
                    .unwrap(),
                serde_json::to_vec(&TestAuthority::new(7).owner()).unwrap(),
                8192,
                (lane, RuntimeWorkloadClass::Ordinary),
            ),
        )
        .await
}

#[tokio::test]
async fn disabled_session_reserve_retains_full_pool_refusal_despite_free_request_permits() {
    // Fill all 16 physical sessions with full live held requests (12 ordinary
    // plus 4 Continuity under the 4-session Ownership floor) while 16 request
    // permits remain free.
    let (fixture, handles, held) = busy_fixture_with_total(0, native_pool::MAX_HTTP_SESSIONS).await;
    assert_eq!(handles.len(), 16);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    let distinct = fixture.endpoint().await;
    let sibling = fixture.transport.endpoint(&handles[0]).await.unwrap();
    for (endpoint, lane) in [(&distinct, Control), (&sibling, Ownership)] {
        for class in [
            RuntimeWorkloadClass::Continuity,
            RuntimeWorkloadClass::Control,
        ] {
            assert_capacity(
                challenge(&fixture, endpoint, lane, class)
                    .await
                    .err()
                    .unwrap(),
                class,
            );
            assert_eq!(fixture.transport.runtime_capacity.available_requests(), 16);
        }
    }
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 16);
    finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn configured_zero_session_reserve_enforces_four_session_ownership_floor() {
    let (fixture, handles, mut held) = busy_fixture(0).await;
    assert_eq!(handles.len(), 12);
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 12);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
    let distinct = fixture.endpoint().await;
    let sibling = fixture.transport.endpoint(&handles[0]).await.unwrap();
    for (endpoint, lane) in [(&distinct, Control), (&sibling, Ownership)] {
        assert_capacity(
            fixture
                .transport
                .native_slot_for(endpoint, lane)
                .await
                .err()
                .expect("ordinary admission must preserve the 4-session floor"),
            RuntimeWorkloadClass::Ordinary,
        );
        assert_capacity(
            challenge(&fixture, endpoint, lane, RuntimeWorkloadClass::Ordinary)
                .await
                .err()
                .unwrap(),
            RuntimeWorkloadClass::Ordinary,
        );
    }
    let mut privileged = Vec::new();
    for (index, class) in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ]
    .into_iter()
    .enumerate()
    {
        let endpoint = fixture.transport.endpoint(&handles[index]).await.unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            challenge(&fixture, &endpoint, Ownership, class),
        )
        .await
        .expect("reserved Ownership slot must complete while 12 ordinary requests stay held")
        .unwrap();
        assert!(response.status.is_success());
        privileged.push(response);
    }
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 16);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert!(held.try_join_next().is_none());
    for response in privileged {
        response.recycle().await.unwrap();
    }
    finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn session_reserve_protects_privileged_requests_on_distinct_runtimes_and_lanes() {
    let (fixture, handles, mut held) = busy_fixture(4).await;
    let distinct = fixture.endpoint().await;
    let sibling = fixture.transport.endpoint(&handles[0]).await.unwrap();
    drop(fixture.transport.native_slot(&sibling).await.unwrap());
    for (endpoint, lane) in [(&distinct, Control), (&sibling, Ownership)] {
        assert_capacity(
            fixture
                .transport
                .native_slot_for(endpoint, lane)
                .await
                .err()
                .expect("ordinary requests must leave reserved sessions free"),
            RuntimeWorkloadClass::Ordinary,
        );
        assert_capacity(
            challenge(&fixture, endpoint, lane, RuntimeWorkloadClass::Ordinary)
                .await
                .err()
                .unwrap(),
            RuntimeWorkloadClass::Ordinary,
        );
        assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
        for class in [
            RuntimeWorkloadClass::Continuity,
            RuntimeWorkloadClass::Control,
        ] {
            let response = tokio::time::timeout(
                Duration::from_secs(2),
                challenge(&fixture, endpoint, lane, class),
            )
            .await
            .expect("privileged request must finish while ordinary bodies remain held")
            .unwrap();
            assert!(response.status.is_success());
            let _: crate::owner_protocol::OwnerChallenge =
                serde_json::from_slice(&response.bytes).unwrap();
            response.recycle().await.unwrap();
            assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
            assert!(
                held.try_join_next().is_none(),
                "ordinary work was interrupted"
            );
        }
    }
    // Occupy all 4 reserved sessions with real live checked-out exchanges
    // alongside the 12 live held ordinary requests (16 full live sessions).
    let first = challenge(
        &fixture,
        &distinct,
        Control,
        RuntimeWorkloadClass::Continuity,
    )
    .await
    .unwrap();
    let second = challenge(&fixture, &sibling, Ownership, RuntimeWorkloadClass::Control)
        .await
        .unwrap();
    let extra_one = fixture.transport.endpoint(&handles[1]).await.unwrap();
    let extra_two = fixture.transport.endpoint(&handles[2]).await.unwrap();
    let third_held = challenge(
        &fixture,
        &extra_one,
        Ownership,
        RuntimeWorkloadClass::Continuity,
    )
    .await
    .unwrap();
    let fourth_held = challenge(
        &fixture,
        &extra_two,
        Ownership,
        RuntimeWorkloadClass::Control,
    )
    .await
    .unwrap();
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 16);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    for class in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ] {
        assert_capacity(
            challenge(&fixture, &distinct, Ownership, class)
                .await
                .err()
                .unwrap(),
            class,
        );
    }
    // Saturated other lanes also bound reuse of an already-busy ordinary lane.
    for endpoint in [&distinct, &sibling] {
        assert_capacity(
            fixture
                .transport
                .native_slot(endpoint)
                .await
                .err()
                .expect("ordinary reuse cannot borrow occupied reserve"),
            RuntimeWorkloadClass::Ordinary,
        );
    }
    first.recycle().await.unwrap();
    let fifth = challenge(
        &fixture,
        &distinct,
        Ownership,
        RuntimeWorkloadClass::Control,
    )
    .await
    .unwrap();
    assert!(fifth.status.is_success());
    assert!(
        held.try_join_next().is_none(),
        "idle eviction must preserve active sessions"
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    second.recycle().await.unwrap();
    third_held.recycle().await.unwrap();
    fourth_held.recycle().await.unwrap();
    fifth.recycle().await.unwrap();
    finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn session_reserve_releases_cancelled_and_panicked_admission_without_evicting_busy_work() {
    let (fixture, handles, mut held) = busy_fixture(15).await;
    let endpoint = fixture.endpoint().await;
    let busy = fixture.transport.endpoint(&handles[0]).await.unwrap();
    let mut waiting = Box::pin(
        RuntimeWorkloadClass::Control
            .scope(fixture.transport.control(&busy, &RequestFrame::Resources)),
    );
    assert!(futures_util::poll!(waiting.as_mut()).is_pending());
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 31);
    drop(waiting);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 31);
    assert!(tokio::time::timeout(
        Duration::from_millis(20),
        RuntimeWorkloadClass::Continuity
            .scope(fixture.transport.control(&busy, &RequestFrame::Resources),)
    )
    .await
    .is_err());
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 31);
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 1);
    assert_capacity(
        fixture
            .transport
            .native_slot(&endpoint)
            .await
            .err()
            .unwrap(),
        RuntimeWorkloadClass::Ordinary,
    );

    held.abort_all();
    while let Some(result) = held.join_next().await {
        assert!(result.unwrap_err().is_cancelled());
    }
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    fixture.drained().await;
    let slot = fixture.transport.native_slot(&endpoint).await.unwrap();
    let lease = fixture
        .transport
        .native_checkout(&endpoint, slot)
        .await
        .unwrap();
    let permit = fixture
        .transport
        .runtime_capacity
        .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
        .unwrap();
    let panic = tokio::spawn(async move {
        let (_lease, _permit) = (lease, permit);
        panic!("test-only native admission unwind");
    });
    assert!(panic.await.unwrap_err().is_panic());
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    fixture
        .transport
        .control(&endpoint, &RequestFrame::Resources)
        .await
        .unwrap();
    // Cached connections still need admission when another lane is busy.
    let slot = fixture
        .transport
        .native_slot_for_class(&busy, Ownership, RuntimeWorkloadClass::Control)
        .await
        .unwrap();
    assert_capacity(
        fixture
            .transport
            .native_slot(&endpoint)
            .await
            .err()
            .unwrap(),
        RuntimeWorkloadClass::Ordinary,
    );
    drop(slot);
    fixture
        .transport
        .control(&endpoint, &RequestFrame::Resources)
        .await
        .unwrap();
    finish(&fixture, handles, held).await;
}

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
        Err(AdapterError::Rejected(_))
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
