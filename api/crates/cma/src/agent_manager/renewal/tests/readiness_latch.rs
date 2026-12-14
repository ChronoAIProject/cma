#[derive(Clone, Default)]
struct LogOutput(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogOutput {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

async fn finish_with_logs(
    coordinator: &OwnershipCoordinator,
    result: Result<(), RenewalFailure>,
) -> String {
    let logs = LogOutput::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_writer(logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    finish(coordinator, result).await;
    let captured = logs.0.lock().unwrap().clone();
    String::from_utf8(captured).unwrap()
}

struct ScriptedProbe {
    calls: AtomicUsize,
}

impl ScriptedProbe {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
        })
    }
}

#[async_trait::async_trait]
impl crate::health::ReadinessProbe for ScriptedProbe {
    async fn ping(&self) -> Result<(), layer2_core::StoreError> {
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        if index == 1 {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
}

async fn settle_paused_tasks() {
    for _ in 0..16 {
        tokio::task::yield_now().await;
    }
}

async fn get_readyz(app: &axum::Router) -> (axum::http::StatusCode, serde_json::Value) {
    use tower::ServiceExt as _;
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::get("/readyz")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

fn confirmed_membership_view(
    updates: &tokio::sync::watch::Receiver<MembershipUpdate>,
) -> (u64, Instant) {
    let MembershipUpdate::Confirmed(view) = updates.borrow().clone() else {
        panic!("expected confirmed membership view");
    };
    (view.sequence, view.valid_until)
}

struct LatchHarness {
    t0: Instant,
    lost: Instant,
    initial_expiry: i64,
    initial_view: (u64, Instant),
    store: Arc<DelayedStore>,
    coord: Arc<OwnershipCoordinator>,
    manager: Arc<AgentManager>,
    dependency: crate::startup::Dependency,
    inner: axum::Router,
    outer: axum::Router,
    updates: tokio::sync::watch::Receiver<MembershipUpdate>,
    running: tokio::task::JoinHandle<Result<(), ()>>,
}

async fn run_latch_timeline_through_skipped_heartbeat(
    policy: layer2_core::agent_ownership::MaintenancePolicy,
) -> LatchHarness {
    let t0 = Instant::now();
    let store = DelayedStore::new(Duration::from_millis(25));
    store.unavailable_heartbeats.store(1, Ordering::SeqCst);
    let coord = OwnershipCoordinator::register_with_policy(
        store.clone(),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
        false,
        policy,
    )
    .await
    .unwrap();
    assert_eq!(
        coord.contains_failures(),
        policy == layer2_core::agent_ownership::MaintenancePolicy::ContainFailures
    );
    assert!(coord.owned().await.is_empty());
    let manager = AgentManager::for_test(
        coord.clone(),
        Arc::new(layer2_core::sandbox::store::InMemorySandboxStore::default()),
        Arc::new(LiveAgentRegistry::default()),
    );
    let dependency = crate::startup::Dependency::default();
    dependency.track_for_test(&manager);
    let probe = ScriptedProbe::new();

    // t=0 ms: Probe #1 succeeds, generation publishes, outer GET /readyz -> 200 ready.
    let inner = dependency.sync_scope_for_test(|| crate::health::router(probe.clone()));
    settle_paused_tasks().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
    let outer = dependency.publish_generation_for_test(inner.clone(), manager.clone());
    let (status, body) = get_readyz(&outer).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ready");
    let initial_expiry = store.member_expiry("manager").await;
    let mut updates = coord.subscribe_membership();
    let initial_view = confirmed_membership_view(&updates);
    updates.borrow_and_update();

    // t=1,000 ms: Probe #2 starts and remains pending.
    tokio::time::sleep_until(t0 + Duration::from_millis(1_000)).await;
    settle_paused_tasks().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 2);

    // t=3,000 ms: Real 2,000 ms deadline times out Probe #2 -> lost=t=3,000 ms.
    tokio::time::sleep_until(t0 + Duration::from_millis(3_000)).await;
    settle_paused_tasks().await;
    let lost = dependency
        .lost_since_for_test()
        .expect("probe timeout must record loss instant");
    assert_eq!(lost, t0 + Duration::from_millis(3_000));
    let (inner_status, inner_body) = get_readyz(&inner).await;
    assert_eq!(inner_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(inner_body["dependency"]["reason"], "deadline");
    let (outer_status, outer_body) = get_readyz(&outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(!manager.confirmed_since(lost));
    assert!(coord
        .acquire(&AgentId("blocked-at-3000".into()))
        .await
        .unwrap()
        .is_none());
    assert!(coord.is_ready());

    // t=Start renewal one heartbeat before the first scripted attempt.
    tokio::time::sleep_until(t0 + Duration::from_millis(4_100 - HEARTBEAT_INTERVAL_MS)).await;
    let running = dependency.sync_scope_for_test(|| spawn(&manager));
    settle_paused_tasks().await;
    assert_eq!(store.heartbeat_attempts(), 0);

    // t=4,000 ms: Probe #3 succeeds -> inner 200, outer STILL 503 reason=store, acquire blocked.
    tokio::time::sleep_until(t0 + Duration::from_millis(4_000)).await;
    settle_paused_tasks().await;
    assert_eq!(probe.calls.load(Ordering::SeqCst), 3);
    let (inner_status, inner_body) = get_readyz(&inner).await;
    assert_eq!(inner_status, axum::http::StatusCode::OK, "{inner_body}");
    let (outer_status, outer_body) = get_readyz(&outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(coord
        .acquire(&AgentId("blocked-at-4000".into()))
        .await
        .unwrap()
        .is_none());

    // t=4,100-4,120 ms: First heartbeat returns pre-write Unavailable -> skipped/RetryAt.
    tokio::time::sleep_until(t0 + Duration::from_millis(4_120)).await;
    settle_paused_tasks().await;
    assert_eq!(store.heartbeat_attempts(), 1);
    assert_eq!(store.heartbeat_commits(), 0);
    assert_eq!(store.unavailable_heartbeats.load(Ordering::SeqCst), 0);
    assert_eq!(store.member_expiry("manager").await, initial_expiry);
    assert!(!updates.has_changed().unwrap());
    assert_eq!(confirmed_membership_view(&updates), initial_view);
    assert!(!manager.confirmed_since(lost));
    let (outer_status, outer_body) = get_readyz(&outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(coord
        .acquire(&AgentId("blocked-at-4120".into()))
        .await
        .unwrap()
        .is_none());

    LatchHarness {
        t0,
        lost,
        initial_expiry,
        initial_view,
        store,
        coord,
        manager,
        dependency,
        inner,
        outer,
        updates,
        running,
    }
}

#[tokio::test(start_paused = true)]
async fn legacy_renewal_confirms_ownership_only_after_non_skipped_tick_and_clears_probe_failed_latch(
) {
    let h = run_latch_timeline_through_skipped_heartbeat(
        layer2_core::agent_ownership::MaintenancePolicy::Legacy,
    )
    .await;

    // t=5,100 ms: Second legacy heartbeat starts (started >= lost) and is still in flight.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(5_100)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_attempts(), 2);
    assert_eq!(h.store.heartbeat_commits(), 0);
    let second_started = h.store.heartbeat_starts.lock().unwrap()[1];
    assert_eq!(second_started, h.t0 + Duration::from_millis(5_100));
    assert!(second_started >= h.lost);
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(h
        .coord
        .acquire(&AgentId("blocked-at-5100".into()))
        .await
        .unwrap()
        .is_none());

    // t=5,120 ms: Second legacy heartbeat commits -> membership & expiry advance, latch clears.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(5_120)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_commits(), 1);
    assert!(h.store.member_expiry("manager").await > h.initial_expiry);
    assert!(h.updates.has_changed().unwrap());
    let (seq_after, valid_until_after) = confirmed_membership_view(&h.updates);
    assert!(seq_after > h.initial_view.0);
    assert!(valid_until_after > h.initial_view.1);
    let (inner_status, _) = get_readyz(&h.inner).await;
    assert_eq!(inner_status, axum::http::StatusCode::OK);
    assert!(h.manager.confirmed_since(h.lost));
    assert!(h.manager.confirmed_since(second_started));
    assert!(!h
        .manager
        .confirmed_since(second_started + Duration::from_millis(1)));
    assert!(h.dependency.available_for_test());
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::OK, "{outer_body}");
    assert_eq!(outer_body["status"], "ready");
    assert!(h.coord.owned().await.is_empty());
    assert!(h
        .coord
        .acquire(&AgentId("recovered-at-5120".into()))
        .await
        .unwrap()
        .is_some());

    h.coord.stop_admission();
    h.running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn legacy_renewal_in_flight_before_probe_failure_does_not_clear_latch() {
    let store = DelayedStore::new(Duration::from_millis(25));
    store.heartbeat_delay_ms.store(500, Ordering::Relaxed);
    let coord = coordinator(store.clone()).await;
    assert!(!coord.contains_failures());
    let manager = AgentManager::for_test(
        coord.clone(),
        Arc::new(layer2_core::sandbox::store::InMemorySandboxStore::default()),
        Arc::new(LiveAgentRegistry::default()),
    );
    let dependency = crate::startup::Dependency::default();
    dependency.track_for_test(&manager);
    dependency.checked(Instant::now(), true);
    assert!(dependency.available_for_test());

    let running = dependency.sync_scope_for_test(|| spawn(&manager));

    // Advance into the middle of the first legacy tick (started at 3.0s, finishes at 3.5s).
    tokio::time::sleep(Duration::from_millis(HEARTBEAT_INTERVAL_MS + 100)).await;
    let t_lost = Instant::now();
    dependency.checked(t_lost, false);
    tokio::time::sleep(Duration::from_millis(50)).await;
    dependency.checked(Instant::now(), true);

    // Let the in-flight tick finish; its started timestamp predates t_lost.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!manager.confirmed_since(t_lost));
    assert!(!dependency.available_for_test());
    assert!(coord
        .acquire(&AgentId("blocked-after-stale-inflight-tick".into()))
        .await
        .unwrap()
        .is_none());

    // The next tick starts after t_lost and clears both the readiness latch and hold.
    tokio::time::sleep(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
    assert!(manager.confirmed_since(t_lost));
    assert!(dependency.available_for_test());
    assert!(coord
        .acquire(&AgentId("recovered-after-fresh-tick".into()))
        .await
        .unwrap()
        .is_some());

    coord.stop_admission();
    running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn contain_failures_renewal_behavior_unchanged_after_probe_failed_latch() {
    let h = run_latch_timeline_through_skipped_heartbeat(
        layer2_core::agent_ownership::MaintenancePolicy::ContainFailures,
    )
    .await;

    // t=4,369 ms: Still 1 attempt (retry spacing is 250 ms after t=4,120 ms).
    tokio::time::sleep_until(h.t0 + Duration::from_millis(4_369)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_attempts(), 1);
    assert_eq!(h.store.heartbeat_commits(), 0);
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");

    // t=4,370 ms: Bounded retry starts; latch remains held while pending.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(4_370)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_attempts(), 2);
    assert_eq!(h.store.heartbeat_commits(), 0);
    let retry_started = h.store.heartbeat_starts.lock().unwrap()[1];
    assert_eq!(retry_started, h.t0 + Duration::from_millis(4_370));
    assert!(retry_started >= h.lost);
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(h
        .coord
        .acquire(&AgentId("cf-blocked-at-4370".into()))
        .await
        .unwrap()
        .is_none());

    // t=4,390 ms: Bounded retry commits -> MaintenanceStep::Confirmed clears latch & hold.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(4_390)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_commits(), 1);
    assert!(h.store.member_expiry("manager").await > h.initial_expiry);
    assert!(h.updates.has_changed().unwrap());
    let (seq_after, valid_until_after) = confirmed_membership_view(&h.updates);
    assert!(seq_after > h.initial_view.0);
    assert!(valid_until_after > h.initial_view.1);
    assert!(h.manager.confirmed_since(h.lost));
    assert!(h.dependency.available_for_test());
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::OK, "{outer_body}");
    assert_eq!(outer_body["status"], "ready");
    assert!(h.coord.owned().await.is_empty());
    assert!(h
        .coord
        .acquire(&AgentId("cf-recovered-at-4390".into()))
        .await
        .unwrap()
        .is_some());

    h.coord.stop_admission();
    h.running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn skipped_legacy_tick_wakes_housekeeping_with_empty_candidates_without_confirming() {
    let t0 = Instant::now();
    let store = DelayedStore::new(Duration::from_millis(25));
    store.unavailable_heartbeats.store(1, Ordering::SeqCst);
    let coord = coordinator(store.clone()).await;
    assert!(!coord.contains_failures());

    let housekeeping_batches = Arc::new(Mutex::new(Vec::<(Instant, usize)>::new()));
    let confirmations = Arc::new(Mutex::new(Vec::<Instant>::new()));
    let batches_ref = housekeeping_batches.clone();
    let confirms_ref = confirmations.clone();

    let running = tokio::spawn(run_observed(
        coord.clone(),
        move |candidates| {
            let batches = batches_ref.clone();
            async move {
                batches
                    .lock()
                    .unwrap()
                    .push((Instant::now(), candidates.len()));
                Ok(())
            }
        },
        move |started| {
            confirms_ref.lock().unwrap().push(started);
        },
    ));

    // First tick at t=3,000-3,020 ms skips (Ok(None)): housekeeping wakes with Vec::new(), no confirm.
    tokio::time::sleep_until(t0 + Duration::from_millis(HEARTBEAT_INTERVAL_MS + 100)).await;
    settle_paused_tasks().await;
    assert_eq!(store.heartbeat_attempts(), 1);
    assert_eq!(store.heartbeat_commits(), 0);
    {
        let batches = housekeeping_batches.lock().unwrap();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].1, 0);
    }
    assert!(confirmations.lock().unwrap().is_empty());

    // Second tick at t=6,000-6,020 ms commits (Ok(Some)): both confirmation and housekeeping fire.
    tokio::time::sleep_until(t0 + Duration::from_millis(HEARTBEAT_INTERVAL_MS * 2 + 100)).await;
    settle_paused_tasks().await;
    assert_eq!(store.heartbeat_commits(), 1);
    {
        let batches = housekeeping_batches.lock().unwrap();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[1].1, 0);
    }
    {
        let confirms = confirmations.lock().unwrap();
        assert_eq!(confirms.len(), 1);
        assert_eq!(
            confirms[0],
            t0 + Duration::from_millis(HEARTBEAT_INTERVAL_MS * 2)
        );
    }

    coord.stop_admission();
    running.await.unwrap().unwrap();
}
