use super::*;
use crate::agent_sandbox::{RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass};
use crate::hosted::HostedControlTransport;

#[path = "native_close_effect_tests.rs"]
mod close_effect;

#[path = "native_close_lane_tests.rs"]
mod close_lane;

#[path = "native_http_reserve_tests.rs"]
mod session_reserve;

#[path = "native_http_pool/telemetry/tests.rs"]
mod telemetry_tests;

#[tokio::test]
async fn native_pool_measurements_distinguish_idle_cache_from_busy_checkout() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-metrics", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = fixture.endpoint().await;
    for _ in 0..2 {
        fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await
            .unwrap();
    }
    let rendered = metrics.render();
    for (kind, value) in [
        ("slots", 1),
        ("cached_connections", 1),
        ("busy", 0),
        ("waiting", 0),
    ] {
        assert!(
            rendered.contains(&format!(
                "cma_adapter_native_http_pool{{pool=\"native\",kind=\"{kind}\"}} {value}"
            )),
            "{rendered}"
        );
    }
    assert_eq!(fixture.state.opened.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    let rendered = metrics.render();
    for kind in ["slots", "cached_connections", "busy", "waiting"] {
        assert!(
            rendered.contains(&format!(
                "cma_adapter_native_http_pool{{pool=\"native\",kind=\"{kind}\"}} 0"
            )),
            "{rendered}"
        );
    }
    assert!(!rendered.contains("sandbox-metrics"));
    assert!(!rendered.contains("agent-sandbox:"));
}

#[tokio::test]
async fn session_reserve_does_not_bypass_a_busy_control_lane_for_authorized_close() {
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let (fixture, handles, mut held) = session_reserve::busy_fixture(4).await;
    let authority = TestAuthority::new(7);
    let runtime = &handles[0];
    let binding = fixture.transport.binding(runtime).await.unwrap();
    let request = close_lane::close_request(7, &binding.sandbox_id);
    let (_, operation, _) = request.authority();
    let mut close = Box::pin(scope(
        authority.clone(),
        fixture.transport.exchange_mutation(runtime, &request),
    ));
    // Without the dedicated close lane, the ownership reserve admits
    // negotiation while StopAgent still waits for a Control connection.
    assert!(tokio::time::timeout(Duration::from_secs(1), close.as_mut())
        .await
        .is_err());
    assert!(authority.is_current());
    assert!(fixture.state.ownership_confirmations.load(Ordering::SeqCst) > 0);
    assert!(held.try_join_next().is_none());
    assert!(!fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|request| request.contains(operation)));
    drop(close);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
    session_reserve::finish(&fixture, handles, held).await;
}

#[tokio::test]
async fn last_request_permit_opens_a_new_connection_once_and_idle_reuse_holds_none() {
    for mode in [
        NativeRuntimeTransport::KubernetesExec,
        NativeRuntimeTransport::KubernetesPortforward,
    ] {
        let fixture = Fixture::with_capacity(
            Mode::Persistent,
            mode,
            crate::agent_sandbox::RuntimeCapacityConfig {
                request_reserve: 0,
                ..Default::default()
            },
        )
        .await;
        fixture
            .transport
            .bind_native_runtime(&handle(), "sandbox-capacity", &"a".repeat(64))
            .await
            .unwrap();
        let endpoint = fixture.endpoint().await;
        let authority = &fixture.transport.runtime_capacity;
        let held: Vec<_> = (0..31)
            .map(|_| {
                authority
                    .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Control)
                    .unwrap()
            })
            .collect();
        assert_eq!(authority.available_requests(), 1);
        for expected_opens in [1, 1] {
            tokio::time::timeout(
                Duration::from_secs(2),
                fixture
                    .transport
                    .control(&endpoint, &RequestFrame::Resources),
            )
            .await
            .expect("no nested request permit wait")
            .unwrap();
            assert_eq!(
                authority.available_requests(),
                1,
                "cached idle socket must not pin a request permit"
            );
            assert_eq!(fixture.state.opened.load(Ordering::SeqCst), expected_opens);
        }
        let last = authority
            .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Control)
            .unwrap();
        let result = fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await;
        assert!(
            matches!(result, Err(AdapterError::RuntimeCapacity(ref failure)) if failure.reason == RuntimeCapacityReason::Exhausted)
        );
        drop((last, held));
        assert_eq!(authority.available_requests(), 32);
        fixture.transport.retire(&handle()).await.unwrap();
    }
}

#[tokio::test]
async fn sixteen_busy_http_slots_refuse_by_name_and_recover_after_release() {
    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let mut held = Vec::new();
    let ordinary_limit =
        native_pool::MAX_HTTP_SESSIONS - native_pool::session::OWNERSHIP_SESSION_RESERVE_FLOOR;
    for index in 0..17 {
        let name = format!("slot-{index}");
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
        if index < ordinary_limit {
            held.push(fixture.transport.native_slot(&endpoint).await.unwrap());
        } else if index < 16 {
            if index == ordinary_limit {
                let error = fixture
                    .transport
                    .native_slot(&endpoint)
                    .await
                    .err()
                    .expect("ordinary admission must preserve the 4-session floor");
                assert!(
                    matches!(error, AdapterError::RuntimeCapacity(ref failure) if failure.reason == RuntimeCapacityReason::NativeHttpSessions && failure.code() == "runtime_request_capacity_exhausted")
                );
            }
            held.push(
                fixture
                    .transport
                    .native_slot_for_class(
                        &endpoint,
                        native_pool::NativeHttpLane::Control,
                        RuntimeWorkloadClass::Control,
                    )
                    .await
                    .unwrap(),
            );
        } else {
            let error = fixture
                .transport
                .native_slot_for_class(
                    &endpoint,
                    native_pool::NativeHttpLane::Control,
                    RuntimeWorkloadClass::Control,
                )
                .await
                .err()
                .unwrap();
            assert!(
                matches!(error, AdapterError::RuntimeCapacity(ref failure) if failure.reason == RuntimeCapacityReason::NativeHttpSessions && failure.code() == "runtime_request_capacity_exhausted")
            );
            drop(held.pop());
            assert!(fixture
                .transport
                .native_slot_for_class(
                    &endpoint,
                    native_pool::NativeHttpLane::Control,
                    RuntimeWorkloadClass::Control,
                )
                .await
                .is_ok());
        }
    }
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 16);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
}

#[tokio::test]
async fn native_conversation_reopen_uses_reserve_without_changing_admitted_identity() {
    let fixture = Fixture::with_capacity(
        Mode::Success,
        NativeRuntimeTransport::KubernetesExec,
        crate::agent_sandbox::RuntimeCapacityConfig {
            stream_reserve: 16,
            request_reserve: 8,
            ..Default::default()
        },
    )
    .await;
    let endpoint = fixture.endpoint().await;
    let held: Vec<_> = (0..48)
        .map(|_| {
            fixture
                .transport
                .runtime_capacity
                .try_acquire(RuntimePermitKind::Stream, RuntimeWorkloadClass::Ordinary)
                .unwrap()
        })
        .collect();
    for kind in [RuntimeStreamKind::Conversation, RuntimeStreamKind::Desktop] {
        assert!(matches!(
            fixture.transport.native_stream(&endpoint, kind).await,
            Err(AdapterError::RuntimeCapacity(_))
        ));
    }
    let stream = fixture
        .transport
        .native_stream(&endpoint, RuntimeStreamKind::ContinuityConversation)
        .await
        .unwrap();
    assert_eq!(fixture.transport.runtime_capacity.available_streams(), 15);
    drop(stream);
    // A nested ordinary transport operation inherits already-admitted recovery.
    let stream = RuntimeWorkloadClass::Continuity
        .scope(
            RuntimeWorkloadClass::Ordinary.scope(
                fixture
                    .transport
                    .native_stream(&endpoint, RuntimeStreamKind::Conversation),
            ),
        )
        .await
        .unwrap();
    drop((stream, held));
    assert_eq!(fixture.transport.runtime_capacity.available_streams(), 64);
}

#[tokio::test]
async fn continuity_and_control_requests_use_reserve_at_full_ordinary_capacity() {
    let fixture = Fixture::with_capacity(
        Mode::Persistent,
        NativeRuntimeTransport::KubernetesExec,
        crate::agent_sandbox::RuntimeCapacityConfig {
            request_reserve: 8,
            ..Default::default()
        },
    )
    .await;
    let endpoint = fixture.endpoint().await;
    let authority = &fixture.transport.runtime_capacity;
    let held: Vec<_> = (0..24)
        .map(|_| {
            authority
                .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
                .unwrap()
        })
        .collect();
    assert!(matches!(
        fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await,
        Err(AdapterError::RuntimeCapacity(_))
    ));
    for class in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ] {
        class
            .scope(
                fixture
                    .transport
                    .control(&endpoint, &RequestFrame::Resources),
            )
            .await
            .unwrap();
        assert_eq!(authority.available_requests(), 8);
    }
    drop(held);
    fixture
        .transport
        .control(&endpoint, &RequestFrame::Resources)
        .await
        .unwrap();
    assert_eq!(authority.available_requests(), 32);
}

fn open_mutation_for(slot: &str, op_id: &str) -> crate::hosted::HostedMutation {
    let (mut request, _) = super::super::super::open::open_fixture();
    request.request.rt_op_id = op_id.into();
    request.request.resources.agent_id = AgentSlot::new(slot);
    request.request.resources.worktree.name = format!("worktree-{slot}");
    request.provenance.as_mut().unwrap().runtime.sandbox_id = "sandbox-one".into();
    crate::hosted::HostedMutation::OpenComplete(request)
}

#[tokio::test]
async fn permit_starvation_queued_control_waiters_hold_no_permits_and_allow_continuity_ownership() {
    use crate::agent_sandbox::RuntimeCapacityConfig;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let fixture = Fixture::with_capacity(
        Mode::Persistent,
        NativeRuntimeTransport::KubernetesExec,
        RuntimeCapacityConfig {
            request_limit: 2,
            request_reserve: 0,
            ..Default::default()
        },
    )
    .await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = fixture.endpoint().await;
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let active = tokio::spawn({
        let transport = fixture.transport.clone();
        let endpoint = endpoint.clone();
        async move { transport.control(&endpoint, &RequestFrame::Resources).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.requests.lock().unwrap().len() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("active Control request reached fixture");
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 1);
    let slot = fixture.transport.native_slot(&endpoint).await.unwrap();
    let mut waiters = tokio::task::JoinSet::new();
    for _ in 0..5 {
        let transport = fixture.transport.clone();
        let endpoint = endpoint.clone();
        waiters.spawn(async move { transport.control(&endpoint, &RequestFrame::Resources).await });
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while Arc::strong_count(&slot) < 13 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("five waiters queued on the busy Control slot");
    tokio::task::yield_now().await;
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        1,
        "queued Control slot waiters must hold zero Request permits"
    );
    let authority = TestAuthority::new(7);
    let lease = tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Continuity ownership negotiation must succeed while Control waiters queue")
    .unwrap()
    .unwrap();
    assert!(authority.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    drop((lease, slot));
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        active.await.unwrap().unwrap(),
        ResponseFrame::Resources(_)
    ));
    while let Some(result) = waiters.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 2);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn permit_starvation_open_complete_burst_preserves_continuity_ownership_headroom() {
    use crate::agent_sandbox::RuntimeCapacityConfig;
    use crate::hosted::HostedMutationReceipt;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let fixture = Fixture::with_capacity(
        Mode::Persistent,
        NativeRuntimeTransport::KubernetesExec,
        RuntimeCapacityConfig {
            request_limit: 4,
            request_reserve: 0,
            ..Default::default()
        },
    )
    .await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = fixture.endpoint().await;
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut opens = tokio::task::JoinSet::new();
    for index in 0..5 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-{index}"), &format!("{index:064x}"));
        opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.state.requests.lock().unwrap().len() < 3 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("three concurrent OpenComplete requests reached fixture");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(fixture.state.requests.lock().unwrap().len(), 3);
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        1,
        "unpooled OpenComplete burst must preserve Continuity headroom"
    );
    {
        let state = fixture.transport.state.lock().await;
        assert!(state.native_http.is_empty());
        assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 3);
        assert!(
            fixture.transport.native_sessions.allocated_count() <= native_pool::MAX_HTTP_SESSIONS
        );
    }
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    let authority = TestAuthority::new(7);
    let lease = tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Continuity ownership negotiation must succeed during OpenComplete burst")
    .unwrap()
    .unwrap();
    assert!(authority.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    drop(lease);
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    let mut completed = 0;
    while let Some(result) = opens.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            HostedMutationReceipt::OpenComplete(_)
        ));
        completed += 1;
    }
    assert_eq!(completed, 5);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 4);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn permit_starvation_concurrent_open_complete_runs_in_parallel_without_blocking_control_or_ownership(
) {
    use crate::hosted::HostedMutationReceipt;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = fixture.endpoint().await;
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let open_a = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-a", &"a".repeat(64));
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    let open_b = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-b", &"b".repeat(64));
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let arrived = {
                let requests = fixture.state.requests.lock().unwrap();
                requests.iter().any(|req| req.contains("agent-a"))
                    && requests.iter().any(|req| req.contains("agent-b"))
            };
            if arrived {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("both distinct OpenComplete calls must reach the runtime concurrently");
    {
        let state = fixture.transport.state.lock().await;
        assert!(state.native_http.is_empty());
        assert_eq!(
            fixture.transport.native_sessions.ephemeral_count(),
            2,
            "ephemeral OpenComplete streams must count against the unified 16-session ceiling"
        );
    }
    let control = tokio::time::timeout(
        Duration::from_secs(2),
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources),
    )
    .await
    .expect("Control request must not block behind concurrent OpenComplete")
    .unwrap();
    assert!(matches!(control, ResponseFrame::Resources(_)));
    let authority = TestAuthority::new(7);
    let lease = tokio::time::timeout(
        Duration::from_secs(2),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Ownership negotiation must not block behind concurrent OpenComplete")
    .unwrap()
    .unwrap();
    assert!(authority.is_current());
    drop(lease);
    assert!(!open_a.is_finished() && !open_b.is_finished());
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    let HostedMutationReceipt::OpenComplete(receipt_a) = open_a.await.unwrap().unwrap() else {
        panic!("expected OpenComplete receipt for agent-a");
    };
    let HostedMutationReceipt::OpenComplete(receipt_b) = open_b.await.unwrap().unwrap() else {
        panic!("expected OpenComplete receipt for agent-b");
    };
    assert_eq!(
        receipt_a.receipt.resources.agent_id,
        AgentSlot::new("agent-a")
    );
    assert_eq!(
        receipt_a.receipt.conversation_id.0.as_ref(),
        "conversation-agent-a"
    );
    assert_eq!(
        receipt_b.receipt.resources.agent_id,
        AgentSlot::new("agent-b")
    );
    assert_eq!(
        receipt_b.receipt.conversation_id.0.as_ref(),
        "conversation-agent-b"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn permit_starvation_ordinary_capacity_exhaustion_preserves_continuity_reserve_for_ownership()
{
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let config = fixture.transport.runtime_capacity.config();
    assert_eq!(config.request_limit, 32);
    assert_eq!(native_pool::MAX_HTTP_SESSIONS, 16);
    assert!(config.request_reserve > 0);
    let mut held = Vec::new();
    while let Ok(permit) = fixture
        .transport
        .runtime_capacity
        .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
    {
        held.push(permit);
    }
    assert_eq!(held.len(), config.usable_requests());
    assert!(fixture
        .transport
        .runtime_capacity
        .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
        .is_err());
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        config.request_reserve
    );
    let endpoint = fixture.endpoint().await;
    let authority = TestAuthority::new(7);
    let lease = tokio::time::timeout(
        Duration::from_secs(3),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Continuity ownership negotiation must complete inside its 3s budget")
    .unwrap()
    .unwrap();
    assert!(authority.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    drop((lease, held));
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}

#[tokio::test]
async fn permit_starvation_distinguishes_pre_send_capacity_refusal_from_ambiguous_confirmation_delivery(
) {
    use crate::owner_protocol::{
        scope, test_support::TestAuthority, OwnershipFailure, OwnershipFailureReason as Reason,
        OwnershipPhase as Phase, ReceiverRevocation, TransportAuthority, TransportOwner,
    };
    use tracing::field::{Field, Visit};
    use tracing::instrument::WithSubscriber as _;
    use tracing_subscriber::{layer::Context, prelude::*, Layer};

    struct ConfirmBarrierAuthority {
        inner: Arc<TestAuthority>,
        on_confirm_start: StdMutex<Option<Box<dyn FnOnce() + Send>>>,
    }
    #[async_trait::async_trait]
    impl TransportAuthority for ConfirmBarrierAuthority {
        fn owner(&self) -> TransportOwner {
            self.inner.owner()
        }
        fn is_current(&self) -> bool {
            self.inner.is_current()
        }
        fn register_receiver(&self, receiver: Arc<dyn ReceiverRevocation>) -> crate::Result<()> {
            self.inner.register_receiver(receiver)
        }
        fn receiver_observed(&self, identity: &str) {
            self.inner.receiver_observed(identity);
        }
        fn begin_receiver_confirmation(&self, identity: &str) -> crate::Result<()> {
            self.inner.begin_receiver_confirmation(identity)?;
            if let Some(callback) = self.on_confirm_start.lock().unwrap().take() {
                callback();
            }
            Ok(())
        }
        fn receiver_confirmed(&self, identity: &str) {
            self.inner.receiver_confirmed(identity);
        }
        async fn check(&self) -> crate::Result<()> {
            self.inner.check().await
        }
        async fn renew_for_challenge(&self) -> crate::Result<()> {
            self.inner.renew_for_challenge().await
        }
        async fn record_failure(&self, failure: OwnershipFailure) {
            self.inner.record_failure(failure).await
        }
        async fn revoked(&self) {
            self.inner.revoked().await
        }
        fn revoke(&self) {
            self.inner.revoke();
        }
    }

    #[derive(Clone, Default)]
    struct StageCapture(Arc<StdMutex<Vec<(String, String, String)>>>);
    impl<S: tracing::Subscriber> Layer<S> for StageCapture {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            if event.metadata().target() != "receiver_ownership" {
                return;
            }
            #[derive(Default)]
            struct Fields {
                phase: Option<String>,
                reason: Option<String>,
                delivery_stage: Option<String>,
            }
            impl Visit for Fields {
                fn record_str(&mut self, field: &Field, value: &str) {
                    match field.name() {
                        "phase" => self.phase = Some(value.into()),
                        "reason" => self.reason = Some(value.into()),
                        "delivery_stage" => self.delivery_stage = Some(value.into()),
                        _ => {}
                    }
                }
                fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                    let text = format!("{value:?}");
                    let trimmed = text.trim_matches('"');
                    self.record_str(field, trimmed);
                }
            }
            let mut fields = Fields::default();
            event.record(&mut fields);
            if let (Some(phase), Some(reason), Some(stage)) =
                (fields.phase, fields.reason, fields.delivery_stage)
            {
                self.0.lock().unwrap().push((phase, reason, stage));
            }
        }
    }

    // Arm 1: Local capacity refusal before confirmation send.
    let pre_send = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    pre_send
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = pre_send.endpoint().await;
    let held = Arc::new(StdMutex::new(Vec::new()));
    let inner_pre = TestAuthority::new(7);
    let authority_pre = Arc::new(ConfirmBarrierAuthority {
        inner: inner_pre.clone(),
        on_confirm_start: StdMutex::new(Some(Box::new({
            let capacity = pre_send.transport.runtime_capacity.clone();
            let held = held.clone();
            move || {
                let mut permits = held.lock().unwrap();
                while let Ok(permit) =
                    capacity.try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Control)
                {
                    permits.push(permit);
                }
            }
        }))),
    });
    let capture_pre = StageCapture::default();
    let result_pre = scope(authority_pre, pre_send.transport.receiver_lease(&endpoint))
        .with_subscriber(tracing_subscriber::registry().with(capture_pre.clone()))
        .await;
    assert!(matches!(result_pre, Err(AdapterError::RuntimeCapacity(_))));
    let failure_pre = inner_pre
        .failure
        .get()
        .expect("recorded pre-send ownership failure");
    assert_eq!(failure_pre.phase, Phase::Confirm);
    assert_eq!(failure_pre.reason, Reason::LocalCapacityRefused);
    assert_eq!(failure_pre.http_status, None);
    assert_eq!(
        capture_pre.0.lock().unwrap().as_slice(),
        &[(
            "confirm".to_string(),
            "local_capacity_refused".to_string(),
            "before_send".to_string()
        )]
    );
    {
        let requests = pre_send.state.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/challenge "))
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/confirm "))
                .count(),
            0
        );
    }
    held.lock().unwrap().clear();
    assert_eq!(pre_send.transport.runtime_capacity.available_requests(), 32);
    pre_send.transport.retire(&handle()).await.unwrap();
    pre_send.drained().await;

    // Arm 2: Lost reply after confirmation reached the receiver.
    let post_send = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    post_send
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let endpoint = post_send.endpoint().await;
    post_send.state.fault.store(2000, Ordering::SeqCst);
    let inner_post = TestAuthority::new(7);
    let capture_post = StageCapture::default();
    let result_post = scope(
        inner_post.clone(),
        post_send.transport.receiver_lease(&endpoint),
    )
    .with_subscriber(tracing_subscriber::registry().with(capture_post.clone()))
    .await;
    assert!(matches!(result_post, Err(AdapterError::Unavailable(_))));
    let failure_post = inner_post
        .failure
        .get()
        .expect("recorded post-send ownership failure");
    assert_eq!(failure_post.phase, Phase::Confirm);
    assert_eq!(failure_post.reason, Reason::TransportUnavailable);
    assert_eq!(failure_post.http_status, None);
    assert_ne!(failure_pre.reason, failure_post.reason);
    assert_eq!(
        capture_post.0.lock().unwrap().as_slice(),
        &[(
            "confirm".to_string(),
            "transport_unavailable".to_string(),
            "after_send".to_string()
        )]
    );
    {
        let requests = post_send.state.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/challenge "))
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/confirm "))
                .count(),
            1
        );
    }
    assert!(!inner_post.is_current());
    assert_eq!(
        post_send.transport.runtime_capacity.available_requests(),
        32
    );
    post_send.transport.retire(&handle()).await.unwrap();
    post_send.drained().await;
}

async fn bind_distinct_runtime(fixture: &Fixture, name: &str, sandbox_id: &str) -> RuntimeHandle {
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let handle = RuntimeHandle::new(format!("agent-sandbox:{name}:{}", sandbox_uid(name)));
    fixture
        .state
        .runtimes
        .lock()
        .unwrap()
        .insert(name.to_owned(), client.control_token(name));
    fixture
        .transport
        .bind_native_runtime(&handle, sandbox_id, &"a".repeat(64))
        .await
        .unwrap();
    handle
}

async fn wait_physical_sessions_drained(fixture: &Fixture) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.allocated_count() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("physical session gate drained after retirement");
}

#[tokio::test]
async fn permit_starvation_40_startup_burst_enforces_unified_16_session_cap_and_ownership_deadline()
{
    use crate::hosted::HostedMutationReceipt;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};
    use std::collections::BTreeSet;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let config = fixture.transport.runtime_capacity.config();
    assert_eq!(config.request_limit, 32);
    assert_eq!(config.request_reserve, 8);
    assert_eq!(native_pool::MAX_HTTP_SESSIONS, 16);
    assert_eq!(native_pool::session::OWNERSHIP_SESSION_RESERVE_FLOOR, 4);
    assert_eq!(
        native_pool::session::effective_session_reserve(config.native_http_session_reserve),
        4
    );

    // Warm one pooled Control session and pre-bind one distinct runtime so we
    // can test both idle pooled lane reuse and a distinct pooled lane under saturation.
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    let endpoint = fixture.endpoint().await;
    let extra_runtime = bind_distinct_runtime(&fixture, "burst-extra", "sandbox-burst-extra").await;
    let extra_endpoint = fixture.transport.endpoint(&extra_runtime).await.unwrap();
    let pod_lists_before = fixture.state.pod_list_reads.load(Ordering::SeqCst);
    let pod_gets_before = fixture.state.pod_get_reads.load(Ordering::SeqCst);

    // Holder + 40 additional distinct startups = 41 callers total:
    // 12 active ordinary Opens at the wire + 29 waiting at admission = 41,
    // leaving 20 free request permits (including all 8 reserved permits).
    const TOTAL_OPENS: usize = 41;
    let expected_ordinary_active =
        native_pool::MAX_HTTP_SESSIONS - native_pool::session::OWNERSHIP_SESSION_RESERVE_FLOOR;
    let expected_waiting = TOTAL_OPENS - expected_ordinary_active;
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut opens = tokio::task::JoinSet::new();
    for index in 0..TOTAL_OPENS {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-{index}"), &format!("{index:064x}"));
        opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let arrived = fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
                .count();
            let waiting = fixture.transport.native_sessions.waiting_ephemeral();
            if arrived == expected_ordinary_active && waiting == expected_waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 active Opens reached wire and remaining 29 entered admission wait");

    // Account for every distinct caller at the wire or admission wait before probing.
    let arrived_opens = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
        .count();
    assert_eq!(arrived_opens, expected_ordinary_active);
    assert_eq!(
        fixture.transport.native_sessions.ephemeral_count(),
        expected_ordinary_active
    );
    assert_eq!(
        fixture.transport.native_sessions.waiting_ephemeral(),
        expected_waiting
    );
    assert_eq!(arrived_opens + expected_waiting, TOTAL_OPENS);
    assert!(
        fixture.transport.native_sessions.allocated_count() <= native_pool::MAX_HTTP_SESSIONS,
        "unified physical sessions exceeded 16-session cap"
    );
    assert!(
        fixture.state.active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS,
        "actual live connections exceeded 16-session cap"
    );
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        config.request_limit - expected_ordinary_active,
        "queued startup waiters must hold zero request permits"
    );

    // One further ordinary caller cannot proceed: neither reusing the warmed
    // idle pooled Control lane nor opening a distinct pooled Control lane.
    for blocked in [&endpoint, &extra_endpoint] {
        let error = fixture
            .transport
            .control(blocked, &RequestFrame::Resources)
            .await
            .err()
            .expect("further ordinary pooled call must not bypass the 4-session floor");
        assert!(matches!(
            error,
            AdapterError::RuntimeCapacity(ref failure)
                if failure.reason == RuntimeCapacityReason::NativeHttpSessions
                    && failure.class == RuntimeWorkloadClass::Ordinary
        ));
    }
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        config.request_limit - expected_ordinary_active
    );

    // Ownership challenge and confirmation must BOTH complete within their
    // common 3-second negotiation deadline while all 41 startup calls are held.
    let authority = TestAuthority::new(7);
    let negotiation_started = std::time::Instant::now();
    let lease = tokio::time::timeout(
        Duration::from_secs(3),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Ownership challenge and confirmation must complete inside their 3s deadline")
    .unwrap()
    .unwrap();
    assert!(negotiation_started.elapsed() < Duration::from_secs(3));
    assert!(authority.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    {
        let requests = fixture.state.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/challenge "))
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains("/manager-ownership/confirm "))
                .count(),
            1
        );
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
                .count(),
            expected_ordinary_active,
            "ordinary holders must remain held until Ownership completes"
        );
    }
    assert!(fixture.transport.native_sessions.allocated_count() <= native_pool::MAX_HTTP_SESSIONS);
    drop(lease);

    // Release startup traffic and require all 41 distinct startup receipts,
    // one wire delivery per operation, zero refusals, and drained permits.
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    let mut receipts = BTreeSet::new();
    while let Some(result) = opens.join_next().await {
        let HostedMutationReceipt::OpenComplete(receipt) = result.unwrap().unwrap() else {
            panic!("expected OpenComplete receipt");
        };
        assert!(receipts.insert((
            receipt.receipt.rt_op_id,
            receipt.receipt.resources.agent_id.as_str().to_owned(),
            receipt.receipt.conversation_id.0.as_ref().to_owned(),
        )));
    }
    assert_eq!(receipts.len(), TOTAL_OPENS);
    {
        let requests = fixture.state.requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
                .count(),
            TOTAL_OPENS
        );
        for index in 0..TOTAL_OPENS {
            let op_id = format!("{index:064x}");
            let slot = format!("agent-{index}");
            let conversation = format!("conversation-{slot}");
            assert!(receipts.contains(&(op_id.clone(), slot, conversation)));
            assert_eq!(
                requests.iter().filter(|req| req.contains(&op_id)).count(),
                1,
                "each OpenComplete operation must be delivered exactly once"
            );
        }
    }

    let peak_live = fixture.state.peak_active.load(Ordering::SeqCst);
    let peak_sessions = fixture.transport.native_sessions.peak_allocated();
    let peak_permits = fixture.transport.runtime_capacity.peak_requests_in_use();
    assert!(
        peak_live <= native_pool::MAX_HTTP_SESSIONS,
        "event-driven peak live connections ({peak_live}) exceeded 16"
    );
    assert!(
        peak_sessions <= native_pool::MAX_HTTP_SESSIONS,
        "event-driven peak allocated sessions ({peak_sessions}) exceeded 16"
    );
    assert!(
        peak_permits <= config.request_limit,
        "event-driven peak acquired request permits ({peak_permits}) exceeded 32"
    );
    assert!(peak_permits >= expected_ordinary_active);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);
    // Sequencing A (Cand13.5) contract: steady-state native HTTP open and reuse
    // intentionally retain fresh complete owned-Pod inventory verification
    // (label-filtered Pod LIST) so a second owned Pod is always detected and
    // refused before any send. Named Pod GET must not replace that ambiguity
    // check here; WPv2 reflector-backed zero-LIST steady-state verification
    // moves to Cand13.6.
    let pod_lists_during_burst =
        fixture.state.pod_list_reads.load(Ordering::SeqCst) - pod_lists_before;
    assert!(
        pod_lists_during_burst >= TOTAL_OPENS,
        "Sequencing A (Cand13.5) must verify complete owned-Pod inventory via Pod LIST \
         for steady-state OpenComplete/Ownership exchanges (WPv2 zero-LIST moves to \
         Cand13.6); saw only {pod_lists_during_burst} Pod LISTs for {TOTAL_OPENS} opens"
    );
    assert_eq!(
        fixture.state.pod_get_reads.load(Ordering::SeqCst),
        pod_gets_before,
        "Sequencing A (Cand13.5) must not bypass complete owned-Pod inventory with named Pod GETs"
    );

    fixture.transport.retire(&extra_runtime).await.unwrap();
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
}

#[tokio::test]
async fn mixed_ordinary_opens_and_pooled_calls_enforce_four_session_ownership_reserve() {
    use crate::hosted::HostedMutationReceipt;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};
    use std::collections::BTreeSet;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    assert_eq!(
        fixture
            .transport
            .runtime_capacity
            .config()
            .native_http_session_reserve,
        0
    );

    // Warm an idle pooled Control lane on handle() and bind 5 distinct runtimes.
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    let endpoint = fixture.endpoint().await;
    let mut pooled_handles = Vec::new();
    let mut pooled_endpoints = Vec::new();
    for index in 0..5 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("mixed-pooled-{index}"),
            &format!("sandbox-mixed-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        pooled_handles.push(rt);
        pooled_endpoints.push(ep);
    }

    // Phase 1: Hold 12 ordinary one-shot Opens, then attempt 4 ordinary pooled
    // calls on distinct pool keys plus 1 ordinary reuse of the idle pooled lane.
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut opens = tokio::task::JoinSet::new();
    for index in 0..12 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-p1-{index}"), &format!("{index:064x}"));
        opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
            .count()
            < 12
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 ordinary one-shot Opens reached the wire");
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 12);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);

    let mut blocked_pooled = tokio::task::JoinSet::new();
    for ep in pooled_endpoints.iter().take(4).cloned() {
        let transport = fixture.transport.clone();
        blocked_pooled.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
    }
    blocked_pooled.spawn({
        let transport = fixture.transport.clone();
        let idle_ep = endpoint.clone();
        async move { transport.control(&idle_ep, &RequestFrame::Resources).await }
    });
    let mut refused_pooled = 0;
    while let Some(result) = blocked_pooled.join_next().await {
        let err = result
            .unwrap()
            .err()
            .expect("ordinary pooled call must not consume reserved Ownership sessions");
        assert!(matches!(
            err,
            AdapterError::RuntimeCapacity(ref failure)
                if failure.reason == RuntimeCapacityReason::NativeHttpSessions
                    && failure.class == RuntimeWorkloadClass::Ordinary
        ));
        refused_pooled += 1;
    }
    assert_eq!(refused_pooled, 5);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
    assert!(fixture.state.active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);

    // Ownership challenge + confirmation MUST finish BEFORE releasing any ordinary holder.
    let authority_1 = TestAuthority::new(7);
    let lease_1 = tokio::time::timeout(
        Duration::from_secs(3),
        scope(
            authority_1.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Ownership negotiation must finish while 12 ordinary Opens stay held")
    .unwrap()
    .unwrap();
    assert!(authority_1.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    assert!(opens.try_join_next().is_none());
    drop(lease_1);

    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    let mut phase1_ops = BTreeSet::new();
    while let Some(result) = opens.join_next().await {
        let HostedMutationReceipt::OpenComplete(receipt) = result.unwrap().unwrap() else {
            panic!("expected OpenComplete receipt");
        };
        assert!(phase1_ops.insert(receipt.receipt.rt_op_id));
    }
    assert_eq!(phase1_ops.len(), 12);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);

    // Phase 2: Hold 4 busy ordinary pooled calls on distinct keys + 12 ordinary
    // one-shot Opens -> at most 8 Opens active (4 pooled + 8 Opens = 12 total),
    // 4 Opens waiting with 0 permits, 5th ordinary pooled refused, Ownership finishes < 3s.
    let controls_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.starts_with("POST /runtime/control "))
        .count();
    let opens_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
        .count();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut busy_pooled = tokio::task::JoinSet::new();
    for ep in pooled_endpoints.iter().take(4).cloned() {
        let transport = fixture.transport.clone();
        busy_pooled.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.starts_with("POST /runtime/control "))
            .count()
            < controls_before + 4
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("4 ordinary pooled calls reached the wire");

    let mut phase2_opens = tokio::task::JoinSet::new();
    for index in 100..112 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-p2-{index}"), &format!("{index:064x}"));
        phase2_opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let arrived = fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
                .count()
                - opens_before;
            if arrived == 8 && fixture.transport.native_sessions.waiting_ephemeral() == 4 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("4 busy pooled + 8 active Opens saturated the 12-session ordinary cap");
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 8);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 4);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 20);
    assert!(matches!(
        fixture
            .transport
            .control(&pooled_endpoints[4], &RequestFrame::Resources)
            .await,
        Err(AdapterError::RuntimeCapacity(ref failure))
            if failure.reason == RuntimeCapacityReason::NativeHttpSessions
    ));

    let authority_2 = TestAuthority::new(8);
    let lease_2 = tokio::time::timeout(
        Duration::from_secs(3),
        scope(
            authority_2.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Ownership negotiation must finish during mixed busy pooled + Open traffic")
    .unwrap()
    .unwrap();
    assert!(authority_2.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        2
    );
    assert!(busy_pooled.try_join_next().is_none());
    assert!(phase2_opens.try_join_next().is_none());
    drop(lease_2);

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    while let Some(result) = busy_pooled.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    let mut phase2_ops = BTreeSet::new();
    while let Some(result) = phase2_opens.join_next().await {
        let HostedMutationReceipt::OpenComplete(receipt) = result.unwrap().unwrap() else {
            panic!("expected OpenComplete receipt");
        };
        assert!(phase2_ops.insert(receipt.receipt.rt_op_id));
    }
    assert_eq!(phase2_ops.len(), 12);
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    assert!(fixture.transport.native_sessions.peak_allocated() <= native_pool::MAX_HTTP_SESSIONS);
    assert!(fixture.transport.runtime_capacity.peak_requests_in_use() <= 32);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);

    for rt in pooled_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
}

#[tokio::test]
async fn ordinary_request_allowance_24_of_32_blocks_25th_ordinary_while_ownership_completes() {
    use crate::hosted::HostedMutationReceipt;
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    let config = fixture.transport.runtime_capacity.config();
    assert_eq!(config.request_limit, 32);
    assert_eq!(config.request_reserve, 8);
    assert_eq!(config.usable_requests(), 24);
    let endpoint = fixture.endpoint().await;

    // Independently occupy all 24 ordinary request permits while keeping all 8
    // reserved permits free before probing Ownership.
    let held: Vec<_> = (0..24)
        .map(|_| {
            fixture
                .transport
                .runtime_capacity
                .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary)
                .unwrap()
        })
        .collect();
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 8);
    assert!(matches!(
        fixture
            .transport
            .runtime_capacity
            .try_acquire(RuntimePermitKind::Request, RuntimeWorkloadClass::Ordinary),
        Err(ref failure) if failure.reason == RuntimeCapacityReason::Exhausted
    ));
    assert!(matches!(
        fixture
            .transport
            .control(&endpoint, &RequestFrame::Resources)
            .await,
        Err(AdapterError::RuntimeCapacity(ref failure))
            if failure.reason == RuntimeCapacityReason::Exhausted
    ));

    // A 25th ordinary one-shot Open must wait without holding any permit or
    // ephemeral session slot while all 8 reserved permits remain free.
    let op_id = "c".repeat(64);
    let open_25 = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-25", &op_id);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_ephemeral() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("25th ordinary Open entered request-permit admission wait");
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 8);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
            .count(),
        0
    );

    // Ownership challenge and confirmation must complete within 3s while all
    // 24 ordinary request permits remain held and the 25th Open waits.
    let authority = TestAuthority::new(7);
    let started = std::time::Instant::now();
    let lease = tokio::time::timeout(
        Duration::from_secs(3),
        scope(
            authority.clone(),
            fixture.transport.receiver_lease(&endpoint),
        ),
    )
    .await
    .expect("Ownership must complete inside 3s using the 8 reserved request permits")
    .unwrap()
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(authority.is_current());
    assert_eq!(
        fixture.state.ownership_confirmations.load(Ordering::SeqCst),
        1
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 8);
    assert!(!open_25.is_finished());
    drop(lease);

    // Release the 24 ordinary permits and verify the 25th Open completes cleanly.
    drop(held);
    let HostedMutationReceipt::OpenComplete(receipt) =
        tokio::time::timeout(Duration::from_secs(3), open_25)
            .await
            .expect("25th Open completes after ordinary permits release")
            .unwrap()
            .unwrap()
    else {
        panic!("expected OpenComplete receipt");
    };
    assert_eq!(receipt.receipt.rt_op_id, op_id);
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(&op_id))
            .count(),
        1
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS);
    assert!(fixture.transport.native_sessions.peak_allocated() <= native_pool::MAX_HTTP_SESSIONS);
    let peak_permits = fixture.transport.runtime_capacity.peak_requests_in_use();
    assert!(
        (25..=config.request_limit).contains(&peak_permits),
        "expected event-driven peak permits in 25..=32, got {peak_permits}"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);

    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
}

#[tokio::test]
async fn detached_receiver_settlement_shares_16_session_cap_with_live_transport() {
    use crate::owner_protocol::{
        scope, test_support::TestAuthority, ReceiverCleanup, TransportAuthority,
    };

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-revoke", &"a".repeat(64))
        .await
        .unwrap();
    let original_endpoint = fixture.endpoint().await;
    let authority = TestAuthority::new(7);
    let lease = scope(
        authority.clone(),
        fixture.transport.receiver_lease(&original_endpoint),
    )
    .await
    .unwrap()
    .unwrap();
    let receiver = authority.receivers.lock().unwrap()[0].clone();
    drop(lease);

    // Advance the live runtime epoch so `receiver.settle()` must fall back to
    // detached `revoke_state` (isolated identity/pool, shared physical gate).
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-revoke", &"b".repeat(64))
        .await
        .unwrap();
    authority.revoke();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;

    // Saturate all 16 physical sessions on the live transport with real held
    // connections (12 ordinary + 4 privileged) while 16 request permits remain free.
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut live_handles = Vec::new();
    let mut live_tasks = tokio::task::JoinSet::new();
    for index in 0..12 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("live-ord-{index}"),
            &format!("sandbox-live-ord-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        live_tasks.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
        live_handles.push(rt);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 12
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.starts_with("POST /runtime/control "))
                .count()
                < 12
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 ordinary live connections reached the fixture");
    let mut fourth_priv = None;
    for index in 0..4 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("live-priv-{index}"),
            &format!("sandbox-live-priv-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        let task = async move {
            RuntimeWorkloadClass::Control
                .scope(transport.control(&ep, &RequestFrame::Resources))
                .await
        };
        if index == 3 {
            fourth_priv = Some(tokio::spawn(task));
        } else {
            live_tasks.spawn(task);
        }
        live_handles.push(rt);
    }
    let fourth_priv = fourth_priv.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 16
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.starts_with("POST /runtime/control "))
                .count()
                < 16
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("16 concurrent live connections reached the fixture");
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
    assert_eq!(
        fixture.transport.runtime_capacity.available_requests(),
        16,
        "16 request permits are free; only the shared 16-session gate may block detached revoke"
    );

    // Detached revoke must NOT open a 17th physical connection.
    let refused = receiver
        .settle()
        .await
        .err()
        .expect("detached revoke must respect the shared 16-session physical ceiling");
    assert!(matches!(
        refused,
        AdapterError::RuntimeCapacity(ref failure)
            if failure.reason == RuntimeCapacityReason::NativeHttpSessions
                && failure.class == RuntimeWorkloadClass::Continuity
    ));
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.transport.native_sessions.peak_allocated(), 16);
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains("/manager-ownership/revoke "))
            .count(),
        0
    );

    // Arm a deterministic teardown barrier on the closing K8s RuntimeStream
    // BEFORE cancelling `fourth_priv`. While teardown is paused, live slot #16
    // becomes idle and is evicted by detached `receiver.settle()`, yet its
    // `PhysicalSlot` MUST remain held until the underlying K8s exec driver
    // actually exits — preventing a 17th live K8s connection during teardown.
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let teardown = client.arm_next_stream_teardown_barrier();
    let opened_before_settle = fixture.state.opened.load(Ordering::SeqCst);

    fourth_priv.abort();
    assert!(fourth_priv.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), teardown.entered)
        .await
        .expect("cancelled connection entered RuntimeStream teardown barrier")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture
            .transport
            .state
            .lock()
            .await
            .native_http
            .values()
            .all(native_pool::busy_slot)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled live slot became idle while teardown stayed held");
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 16);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);

    // Launch detached settlement while slot #16's teardown is still paused:
    // it must evict the idle live entry (`native_http.len() == 15`), then wait
    // WITHOUT opening a 17th K8s connection until teardown actually finishes.
    let settle = tokio::spawn({
        let receiver = receiver.clone();
        async move { receiver.settle().await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.state.lock().await.native_http.len() != 15 {
            assert!(
                !settle.is_finished(),
                "detached settle finished before RuntimeStream teardown released slot"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("detached settle evicted idle live slot and began awaiting teardown");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(
        !settle.is_finished(),
        "replacement settlement must wait until K8s RuntimeStream teardown completes"
    );
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 16);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 16);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before_settle,
        "replacement K8s connection must not open while closing teardown is pending"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains("/manager-ownership/revoke "))
            .count(),
        0
    );

    // Release teardown: K8s exec driver exits, PhysicalSlot drops, and detached
    // settlement wakes up, opens the replacement <= 16, and completes revoke.
    teardown.release.send(()).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), settle)
            .await
            .expect("detached settle completed after RuntimeStream teardown finished")
            .unwrap()
            .unwrap(),
        ReceiverCleanup::Acknowledged
    );
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before_settle + 1,
        "replacement K8s connection must open only after teardown completed"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains("/manager-ownership/revoke "))
            .count(),
        1
    );
    assert!(
        fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS,
        "actual concurrent connections across live + detached exceeded 16"
    );
    assert!(fixture.transport.native_sessions.peak_allocated() <= native_pool::MAX_HTTP_SESSIONS);

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    while let Some(result) = live_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in live_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
}

#[tokio::test]
async fn ambiguous_second_owned_pod_refuses_ephemeral_and_reused_open_with_zero_deliveries() {
    use crate::hosted::HostedMutationReceipt;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-one", &"a".repeat(64))
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));

    // Arm 1: Ephemeral OpenComplete transitions from 1 -> 2 owned Pods while
    // queued at admission wait (original Pod stays Ready with identical UID).
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut active_opens = tokio::task::JoinSet::new();
    for index in 0..12 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-ok-{index}"), &format!("{index:064x}"));
        active_opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
            .count()
            < 12
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12 ordinary Opens reached wire before flipping duplicate owned Pod");
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 12);

    let ambiguous_open_op = "f".repeat(64);
    let queued_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-ambiguous", &ambiguous_open_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_ephemeral() != 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("13th Open entered admission wait after initial 1-Pod observation");

    fixture
        .state
        .duplicate_owned_pod
        .store(true, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    while let Some(result) = active_opens.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            HostedMutationReceipt::OpenComplete(_)
        ));
    }
    let open_err = tokio::time::timeout(Duration::from_secs(3), queued_open)
        .await
        .expect("queued Open terminated after admission wait")
        .unwrap()
        .expect_err("second owned Pod must refuse queued ephemeral Open before send");
    assert!(
        matches!(open_err, AdapterError::Unavailable(ref detail) if detail.contains("multiple owned Pods")),
        "unexpected error for ambiguous owned Pods on ephemeral Open: {open_err:?}"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(&ambiguous_open_op) || req.contains("agent-ambiguous"))
            .count(),
        0,
        "ambiguous ephemeral Open must deliver zero runtime mutations"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);

    // Arm 2: Reused pooled mutation transitions from 1 -> 2 owned Pods during
    // checkout wait while the originally bound Pod stays Ready with identical UID.
    fixture
        .state
        .duplicate_owned_pod
        .store(false, Ordering::SeqCst);
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    let endpoint = fixture.endpoint().await;
    let slot = fixture.transport.native_slot(&endpoint).await.unwrap();
    let controls_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.starts_with("POST /runtime/control "))
        .count();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let active_control = tokio::spawn({
        let transport = fixture.transport.clone();
        async move { transport.exchange(&handle(), RequestFrame::Resources).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.starts_with("POST /runtime/control "))
            .count()
            <= controls_before
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("active Control call reached wire on cached connection");

    let stop_request = close_lane::close_request(7, "sandbox-one");
    let (_, stop_op_id, _) = stop_request.authority();
    let stop_op_id = stop_op_id.to_owned();
    let queued_stop = tokio::spawn({
        let transport = fixture.transport.clone();
        async move { transport.exchange_mutation(&handle(), &stop_request).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while Arc::strong_count(&slot) < 5 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pooled mutation queued behind busy cached Control connection");

    fixture
        .state
        .duplicate_owned_pod
        .store(true, Ordering::SeqCst);
    drop(slot);
    fixture.state.hold_response.store(false, Ordering::SeqCst);
    assert!(matches!(
        active_control.await.unwrap().unwrap(),
        ResponseFrame::Resources(_)
    ));
    let reused_err = tokio::time::timeout(Duration::from_secs(3), queued_stop)
        .await
        .expect("queued pooled mutation terminated after checkout wait")
        .unwrap()
        .expect_err("second owned Pod must refuse reused pooled mutation before send");
    assert!(
        matches!(reused_err, AdapterError::Unavailable(ref detail) if detail.contains("multiple owned Pods")),
        "unexpected error for ambiguous owned Pods on reused pooled mutation: {reused_err:?}"
    );
    assert_eq!(
        fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.contains(&stop_op_id))
            .count(),
        0,
        "ambiguous reused pooled mutation must deliver zero runtime mutations"
    );
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);

    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
}

fn assert_single_ordinary_winner(
    first: crate::Result<Arc<native_pool::NativeHttpSlot>>,
    second: crate::Result<Arc<native_pool::NativeHttpSlot>>,
) -> Arc<native_pool::NativeHttpSlot> {
    match (first, second) {
        (Ok(winner), Err(err)) | (Err(err), Ok(winner)) => {
            assert!(
                matches!(
                    err,
                    AdapterError::RuntimeCapacity(ref failure)
                        if failure.reason == RuntimeCapacityReason::NativeHttpSessions
                            && failure.class == RuntimeWorkloadClass::Ordinary
                ),
                "expected typed Ordinary NativeHttpSessions refusal for losing racer, got {err:?}"
            );
            winner
        }
        (Ok(_), Ok(_)) => panic!("both independent pools admitted a 12th/13th ordinary slot"),
        (Err(first), Err(second)) => {
            panic!(
                "neither independent pool admitted the 12th ordinary slot: {first:?} / {second:?}"
            )
        }
    }
}

async fn bind_on_transport(
    fixture: &Fixture,
    transport: &ProviderHostedControlTransport,
    name: &str,
    sandbox_id: &str,
) -> RuntimeHandle {
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let handle = RuntimeHandle::new(format!("agent-sandbox:{name}:{}", sandbox_uid(name)));
    fixture
        .state
        .runtimes
        .lock()
        .unwrap()
        .insert(name.to_owned(), client.control_token(name));
    transport
        .bind_native_runtime(&handle, sandbox_id, &"a".repeat(64))
        .await
        .unwrap();
    handle
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_pools_racing_for_twelfth_ordinary_slot_preserve_four_session_ownership_reserve()
{
    use crate::owner_protocol::{test_support::TestAuthority, TransportAuthority};
    use native_pool::NativeHttpLane::{Control, Ownership, Status};

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    // Build an independent second pool (same pattern as `native_status.rs`
    // isolated boot probes) with its own `TransportState` mutex sharing the
    // live transport's `Arc<PhysicalSessionGate>`.
    let mut probe = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
        client.as_ref().clone(),
        NativeRuntimeTransport::KubernetesExec,
    )
    .unwrap();
    probe.native_sessions = fixture.transport.native_sessions.clone();
    let probe = Arc::new(probe);
    assert!(!Arc::ptr_eq(&fixture.transport.state, &probe.state));
    assert!(Arc::ptr_eq(
        &fixture.transport.native_sessions,
        &probe.native_sessions
    ));

    // Warm one idle pooled Control slot on the live transport and one idle
    // pooled Status slot on the isolated probe transport before saturating 11
    // ordinary sessions so both idle-reuse and new-slot races are exercised.
    let reuse_a_rt = bind_distinct_runtime(&fixture, "race-reuse-a", "sandbox-race-reuse-a").await;
    let ep_reuse_a = fixture.transport.endpoint(&reuse_a_rt).await.unwrap();
    assert!(matches!(
        fixture
            .transport
            .control(&ep_reuse_a, &RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));

    let reuse_b_rt =
        bind_on_transport(&fixture, &probe, "race-reuse-b", "sandbox-race-reuse-b").await;
    let ep_reuse_b = probe.endpoint(&reuse_b_rt).await.unwrap();
    let status_body = serde_json::to_vec(&RequestFrame::Resources).unwrap();
    probe
        .native_http_for(
            &ep_reuse_b,
            http::Method::POST,
            ep_reuse_b.control().unwrap(),
            status_body,
            8192,
            (Status, RuntimeWorkloadClass::Ordinary),
        )
        .await
        .unwrap()
        .recycle()
        .await
        .unwrap();

    // Hold 11 live ordinary sessions on the live pool.
    let controls_before = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.starts_with("POST /runtime/control "))
        .count();
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    let mut held_handles = Vec::new();
    let mut held_tasks = tokio::task::JoinSet::new();
    for index in 0..11 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("race-held-{index}"),
            &format!("sandbox-race-held-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        held_tasks.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
        held_handles.push(rt);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture
            .state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|req| req.starts_with("POST /runtime/control "))
            .count()
            < controls_before + 11
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("11 live ordinary sessions reached the fixture");
    assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 12);
    assert_eq!(probe.state.lock().await.native_http.len(), 1);

    // Arm 1: Idle pooled reuse vs Idle pooled reuse across both independent pools.
    for _ in 0..8 {
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_reuse_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_reuse_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        drop(winner);
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    // Arm 2: Idle pooled reuse on live pool vs New pooled creation on isolated probe pool.
    for round in 0..8 {
        let rt_new_b = bind_on_transport(
            &fixture,
            &probe,
            &format!("race-mix-b-{round}"),
            &format!("sandbox-race-mix-b-{round}"),
        )
        .await;
        let ep_new_b = probe.endpoint(&rt_new_b).await.unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_reuse_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_new_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        drop(winner);
        probe.retire(&rt_new_b).await.unwrap();
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    // Arm 3: New pooled creation vs New pooled creation across both independent
    // pools; on the final round keep the 12th ordinary winner held and prove
    // all 4 Ownership slots remain available and complete live exchanges.
    for round in 0..8 {
        let rt_new_a = bind_distinct_runtime(
            &fixture,
            &format!("race-new-a-{round}"),
            &format!("sandbox-race-new-a-{round}"),
        )
        .await;
        let ep_new_a = fixture.transport.endpoint(&rt_new_a).await.unwrap();
        let rt_new_b = bind_on_transport(
            &fixture,
            &probe,
            &format!("race-new-b-{round}"),
            &format!("sandbox-race-new-b-{round}"),
        )
        .await;
        let ep_new_b = probe.endpoint(&rt_new_b).await.unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let task_a = tokio::spawn({
            let transport = fixture.transport.clone();
            let endpoint = ep_new_a.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Control).await
            }
        });
        let task_b = tokio::spawn({
            let transport = probe.clone();
            let endpoint = ep_new_b.clone();
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                transport.native_slot_for(&endpoint, Status).await
            }
        });
        let winner = assert_single_ordinary_winner(task_a.await.unwrap(), task_b.await.unwrap());
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 12);
        assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
        if round == 7 {
            let mut ownership_responses = Vec::new();
            for (index, class) in [
                RuntimeWorkloadClass::Continuity,
                RuntimeWorkloadClass::Control,
                RuntimeWorkloadClass::Continuity,
                RuntimeWorkloadClass::Control,
            ]
            .into_iter()
            .enumerate()
            {
                let ep = fixture
                    .transport
                    .endpoint(&held_handles[index])
                    .await
                    .unwrap();
                let response = tokio::time::timeout(
                    Duration::from_secs(3),
                    class.scope(fixture.transport.native_http_for(
                        &ep,
                        http::Method::POST,
                        ep.control()
                            .unwrap()
                            .join("/runtime/agents/agent-1/manager-ownership/challenge")
                            .unwrap(),
                        serde_json::to_vec(&TestAuthority::new(7).owner()).unwrap(),
                        8192,
                        (Ownership, RuntimeWorkloadClass::Ordinary),
                    )),
                )
                .await
                .expect("all 4 Ownership reserve slots must remain available while 12 ordinary slots stay busy")
                .unwrap();
                assert!(response.status.is_success());
                ownership_responses.push(response);
            }
            assert_eq!(fixture.transport.native_sessions.allocated_count(), 16);
            assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
            assert!(
                fixture.transport.native_sessions.peak_allocated()
                    <= native_pool::MAX_HTTP_SESSIONS
            );
            assert!(
                fixture.state.peak_active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS
            );
            assert!(held_tasks.try_join_next().is_none());
            for response in ownership_responses {
                response.recycle().await.unwrap();
            }
        }
        drop(winner);
        fixture.transport.retire(&rt_new_a).await.unwrap();
        probe.retire(&rt_new_b).await.unwrap();
        assert_eq!(fixture.transport.native_sessions.ordinary_in_use(), 11);
    }

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    while let Some(result) = held_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in held_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&reuse_a_rt).await.unwrap();
    probe.retire(&reuse_b_rt).await.unwrap();
    drop(probe);
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.native_sessions.peak_ordinary_in_use(), 12);
}

#[tokio::test]
async fn ephemeral_open_holds_physical_slot_until_stream_teardown_completes() {
    use crate::hosted::HostedMutationReceipt;

    let fixture = Fixture::start(Mode::Persistent, NativeRuntimeTransport::KubernetesExec).await;
    fixture
        .transport
        .bind_native_runtime(&handle(), "sandbox-eph-teardown", &"a".repeat(64))
        .await
        .unwrap();

    // Hold 11 ordinary pooled connections + 1 ordinary ephemeral one-shot Open
    // to saturate the 12-session ordinary allowance.
    fixture.state.hold_response.store(true, Ordering::SeqCst);
    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut pooled_handles = Vec::new();
    let mut pooled_tasks = tokio::task::JoinSet::new();
    for index in 0..11 {
        let rt = bind_distinct_runtime(
            &fixture,
            &format!("eph-td-ord-{index}"),
            &format!("sandbox-eph-td-ord-{index}"),
        )
        .await;
        let ep = fixture.transport.endpoint(&rt).await.unwrap();
        let transport = fixture.transport.clone();
        pooled_tasks.spawn(async move { transport.control(&ep, &RequestFrame::Resources).await });
        pooled_handles.push(rt);
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 11 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("11 ordinary pooled connections reached the fixture");

    let first_op = "1".repeat(64);
    let first_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-teardown-1", &first_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while fixture.state.active.load(Ordering::SeqCst) < 12
            || fixture
                .state
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|req| req.contains(&first_op))
                .count()
                == 0
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("12th ordinary ephemeral Open reached the fixture");
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);

    // Arm teardown barrier BEFORE cancelling the ephemeral Open; PhysicalSlot
    // must remain occupied until the underlying K8s exec driver actually exits.
    let RuntimeDiscovery::AgentSandbox(client) = &fixture.transport.client else {
        unreachable!()
    };
    let teardown = client.arm_next_stream_teardown_barrier();
    let opened_before = fixture.state.opened.load(Ordering::SeqCst);

    first_open.abort();
    assert!(first_open.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(2), teardown.entered)
        .await
        .expect("cancelled ephemeral Open entered RuntimeStream teardown barrier")
        .unwrap();
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.transport.native_sessions.allocated_count(), 12);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);

    // A replacement ordinary Open must wait until teardown finishes rather than
    // opening a 13th ordinary connection while the cancelled stream tears down.
    let second_op = "2".repeat(64);
    let second_open = tokio::spawn({
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for("agent-teardown-2", &second_op);
        async move { transport.exchange_mutation(&handle(), &mutation).await }
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        while fixture.transport.native_sessions.waiting_ephemeral() != 1 {
            assert!(
                !second_open.is_finished(),
                "replacement Open finished before cancelled ephemeral teardown completed"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("replacement Open waited on PhysicalSessionGate during ephemeral teardown");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!second_open.is_finished());
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 1);
    assert_eq!(fixture.state.active.load(Ordering::SeqCst), 12);
    assert_eq!(fixture.state.peak_active.load(Ordering::SeqCst), 12);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before,
        "replacement Open must not open a K8s stream while cancelled ephemeral teardown is pending"
    );

    // Release teardown and allow the replacement Open to complete cleanly.
    fixture
        .state
        .hold_open_response
        .store(false, Ordering::SeqCst);
    teardown.release.send(()).unwrap();
    let HostedMutationReceipt::OpenComplete(receipt) =
        tokio::time::timeout(Duration::from_secs(3), second_open)
            .await
            .expect("replacement Open completed after ephemeral teardown finished")
            .unwrap()
            .unwrap()
    else {
        panic!("expected OpenComplete receipt");
    };
    assert_eq!(receipt.receipt.rt_op_id, second_op);
    assert_eq!(
        fixture.state.opened.load(Ordering::SeqCst),
        opened_before + 1
    );
    assert!(fixture.state.peak_active.load(Ordering::SeqCst) <= 12);
    assert_eq!(fixture.transport.native_sessions.ephemeral_count(), 0);
    assert_eq!(fixture.transport.native_sessions.waiting_ephemeral(), 0);

    fixture.state.hold_response.store(false, Ordering::SeqCst);
    while let Some(result) = pooled_tasks.join_next().await {
        assert!(matches!(
            result.unwrap().unwrap(),
            ResponseFrame::Resources(_)
        ));
    }
    for rt in pooled_handles {
        fixture.transport.retire(&rt).await.unwrap();
    }
    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
    wait_physical_sessions_drained(&fixture).await;
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
}
