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

    let (fixture, handles, mut held) = session_reserve::busy_fixture(2).await;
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
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 18);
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
        if index < 16 {
            held.push(fixture.transport.native_slot(&endpoint).await.unwrap());
        } else {
            let error = fixture
                .transport
                .native_slot(&endpoint)
                .await
                .err()
                .unwrap();
            assert!(
                matches!(error, AdapterError::RuntimeCapacity(ref failure) if failure.reason == RuntimeCapacityReason::NativeHttpSessions && failure.code() == "runtime_request_capacity_exhausted")
            );
            drop(held.pop());
            assert!(fixture.transport.native_slot(&endpoint).await.is_ok());
        }
    }
    assert_eq!(fixture.transport.state.lock().await.native_http.len(), 16);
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
        assert_eq!(state.ephemeral_sessions(), 3);
        assert!(
            state.native_http.len() + state.ephemeral_sessions() <= native_pool::MAX_HTTP_SESSIONS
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
    assert_eq!(fixture.transport.state.lock().await.ephemeral_sessions(), 0);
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
            state.ephemeral_sessions(),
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
    assert_eq!(fixture.transport.state.lock().await.ephemeral_sessions(), 0);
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
    assert_eq!(fixture.transport.state.lock().await.ephemeral_sessions(), 0);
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

#[tokio::test]
async fn permit_starvation_40_startup_burst_enforces_unified_16_session_cap_and_ownership_deadline()
{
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
    assert_eq!(native_pool::MAX_HTTP_SESSIONS, 16);

    // Warm one pooled Control session so pooled + ephemeral share the same
    // 16-session ceiling and steady-state OpenComplete performs zero Pod LISTs.
    assert!(matches!(
        fixture
            .transport
            .exchange(&handle(), RequestFrame::Resources)
            .await
            .unwrap(),
        ResponseFrame::Resources(_)
    ));
    let endpoint = fixture.endpoint().await;
    let pod_lists_before = fixture.state.pod_list_reads.load(Ordering::SeqCst);
    let pod_gets_before = fixture.state.pod_get_reads.load(Ordering::SeqCst);

    let sampling = Arc::new(AtomicBool::new(true));
    let peak_unified_sessions = Arc::new(AtomicUsize::new(0));
    let peak_in_use_permits = Arc::new(AtomicUsize::new(0));
    let sampler = tokio::spawn({
        let transport = fixture.transport.clone();
        let sampling = sampling.clone();
        let peak_sessions = peak_unified_sessions.clone();
        let peak_permits = peak_in_use_permits.clone();
        async move {
            while sampling.load(Ordering::Relaxed) {
                let in_use = config
                    .request_limit
                    .saturating_sub(transport.runtime_capacity.available_requests());
                peak_permits.fetch_max(in_use, Ordering::SeqCst);
                if let Ok(state) = transport.state.try_lock() {
                    let total = state.native_http.len() + state.ephemeral_sessions();
                    peak_sessions.fetch_max(total, Ordering::SeqCst);
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    });

    fixture
        .state
        .hold_open_response
        .store(true, Ordering::SeqCst);
    let mut opens = tokio::task::JoinSet::new();
    for index in 0..40 {
        let transport = fixture.transport.clone();
        let mutation = open_mutation_for(&format!("agent-{index}"), &format!("{index:064x}"));
        opens.spawn(async move { transport.exchange_mutation(&handle(), &mutation).await });
    }
    let expected_ordinary_ephemeral = native_pool::MAX_HTTP_SESSIONS - 4;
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
            if arrived >= expected_ordinary_ephemeral {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("ordinary startup burst filled available ephemeral session slots");
    tokio::time::sleep(Duration::from_millis(30)).await;

    // Measure actual live sessions and request permits while 40 startup calls are held.
    let arrived_opens = fixture
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|req| req.contains(crate::wire::v4::OPEN_AGENT_COMPLETE_PATH))
        .count();
    assert_eq!(arrived_opens, expected_ordinary_ephemeral);
    let (pooled_count, ephemeral_count) = {
        let state = fixture.transport.state.lock().await;
        (state.native_http.len(), state.ephemeral_sessions())
    };
    let unified_total = pooled_count + ephemeral_count;
    peak_unified_sessions.fetch_max(unified_total, Ordering::SeqCst);
    let in_use_permits = config
        .request_limit
        .saturating_sub(fixture.transport.runtime_capacity.available_requests());
    peak_in_use_permits.fetch_max(in_use_permits, Ordering::SeqCst);
    assert_eq!(ephemeral_count, expected_ordinary_ephemeral);
    assert!(
        unified_total <= native_pool::MAX_HTTP_SESSIONS,
        "pooled ({pooled_count}) + ephemeral ({ephemeral_count}) exceeded 16-session cap"
    );
    assert!(
        fixture.state.active.load(Ordering::SeqCst) <= native_pool::MAX_HTTP_SESSIONS,
        "actual live connections exceeded 16-session cap"
    );
    assert_eq!(
        in_use_permits, expected_ordinary_ephemeral,
        "queued startup waiters must hold zero request permits"
    );
    assert!(
        fixture.transport.runtime_capacity.available_requests() >= config.request_reserve,
        "Continuity request reserve must remain intact under 40-startup burst"
    );

    // Ownership challenge and confirmation must BOTH complete within their
    // common 3-second negotiation deadline while all 40 startup calls are held.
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
    }
    {
        let state = fixture.transport.state.lock().await;
        let total = state.native_http.len() + state.ephemeral_sessions();
        peak_unified_sessions.fetch_max(total, Ordering::SeqCst);
        assert!(total <= native_pool::MAX_HTTP_SESSIONS);
    }
    drop(lease);

    // Release startup traffic and verify all 40 complete while peak caps hold.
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
    assert_eq!(completed, 40);

    sampling.store(false, Ordering::Relaxed);
    sampler.await.unwrap();

    let peak_live = fixture.state.peak_active.load(Ordering::SeqCst);
    let peak_sessions = peak_unified_sessions.load(Ordering::SeqCst);
    let peak_permits = peak_in_use_permits.load(Ordering::SeqCst);
    assert!(
        peak_live <= native_pool::MAX_HTTP_SESSIONS,
        "peak actual live connections ({peak_live}) exceeded 16"
    );
    assert!(
        peak_sessions <= native_pool::MAX_HTTP_SESSIONS,
        "peak unified sessions ({peak_sessions}) exceeded 16"
    );
    assert!(
        peak_permits <= config.request_limit,
        "peak in-use request permits ({peak_permits}) exceeded 32"
    );
    assert!(peak_permits >= expected_ordinary_ephemeral);
    assert_eq!(fixture.transport.runtime_capacity.available_requests(), 32);
    assert_eq!(fixture.transport.state.lock().await.ephemeral_sessions(), 0);
    assert_eq!(
        fixture.state.pod_list_reads.load(Ordering::SeqCst),
        pod_lists_before,
        "steady-state OpenComplete burst and Ownership must issue zero Pod LISTs"
    );
    assert!(
        fixture.state.pod_get_reads.load(Ordering::SeqCst) > pod_gets_before,
        "steady-state verification must use named Pod GETs"
    );

    fixture.transport.retire(&handle()).await.unwrap();
    fixture.drained().await;
}
