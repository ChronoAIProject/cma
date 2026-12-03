use super::*;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, AgentPlacementTarget, Membership, OwnershipLease,
    OwnershipStore, OwnershipToken, ParentPlacement, DEFAULT_MAX_OWNED_AGENTS,
};
use std::sync::atomic::AtomicUsize;

#[path = "containment_tests.rs"]
mod containment;
#[path = "receiver_fairness_tests.rs"]
mod receiver_fairness;

struct DelayedStore {
    inner: Arc<MemoryOwnershipStore>,
    delay: Duration,
    heartbeat_delay_ms: AtomicUsize,
    unavailable_heartbeats: AtomicUsize,
    calls: Mutex<BTreeMap<String, Vec<Instant>>>,
    heartbeat_starts: Mutex<Vec<Instant>>,
    heartbeat_completions: Mutex<Vec<(Instant, Result<i64, ()>)>>,
}

impl DelayedStore {
    fn new(delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(MemoryOwnershipStore::default()),
            delay,
            heartbeat_delay_ms: AtomicUsize::new(20),
            unavailable_heartbeats: AtomicUsize::new(0),
            calls: Mutex::default(),
            heartbeat_starts: Mutex::default(),
            heartbeat_completions: Mutex::default(),
        })
    }

    fn record(&self, key: &str) {
        self.calls
            .lock()
            .unwrap()
            .entry(key.into())
            .or_default()
            .push(Instant::now());
    }

    async fn member_expiry(&self, id: &str) -> i64 {
        self.inner
            .membership()
            .await
            .unwrap()
            .members
            .into_iter()
            .find(|member| member.instance_id == id)
            .unwrap()
            .expires_at_ms
    }

    fn heartbeat_attempts(&self) -> usize {
        self.heartbeat_starts.lock().unwrap().len()
    }

    fn heartbeat_commits(&self) -> usize {
        self.heartbeat_completions
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, result)| result.is_ok())
            .count()
    }
}

#[async_trait::async_trait]
impl OwnershipStore for DelayedStore {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        self.heartbeat_starts.lock().unwrap().push(Instant::now());
        tokio::time::sleep(Duration::from_millis(
            self.heartbeat_delay_ms.load(Ordering::Relaxed) as u64,
        ))
        .await;
        self.record("membership");
        // Fail before the member row changes, as a refused store call would.
        if self
            .unavailable_heartbeats
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                left.checked_sub(1)
            })
            .is_ok()
        {
            self.heartbeat_completions
                .lock()
                .unwrap()
                .push((Instant::now(), Err(())));
            return Err(OwnershipError::Unavailable("heartbeat refused".into()));
        }
        let membership = self.inner.heartbeat(id, draining).await?;
        let expiry = membership
            .members
            .iter()
            .find(|member| member.instance_id == id)
            .map(|member| member.expires_at_ms)
            .unwrap_or_default();
        self.heartbeat_completions
            .lock()
            .unwrap()
            .push((Instant::now(), Ok(expiry)));
        Ok(membership)
    }
    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.inner.membership().await
    }
    async fn owner(&self, id: &AgentId) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.owner(id).await
    }
    async fn has_owner_history(&self, id: &AgentId) -> Result<bool, OwnershipError> {
        self.inner.has_owner_history(id).await
    }
    async fn acquire(
        &self,
        id: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.acquire(id, instance).await
    }
    async fn placement_target(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        self.inner.placement_target(id).await
    }
    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        self.inner.acquire_target(target, instance).await
    }
    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        self.inner.parent_placement()
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        let delay = if token.agent_id.as_str() == "healthy" {
            Duration::from_millis(20)
        } else {
            self.delay
        };
        tokio::time::sleep(delay).await;
        self.record(token.agent_id.as_str());
        self.inner.renew(token).await
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

async fn coordinator(store: Arc<DelayedStore>) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn stalled_housekeeping_does_not_delay_member_or_owner_renewals_at_capacity() {
    for count in [1, 10, 50, DEFAULT_MAX_OWNED_AGENTS] {
        let store = DelayedStore::new(Duration::from_millis(25));
        let coordinator = coordinator(store.clone()).await;
        let mut owners = Vec::new();
        for index in 0..count {
            owners.push(
                coordinator
                    .acquire(&AgentId(format!("agent-{index:03}")))
                    .await
                    .unwrap()
                    .unwrap(),
            );
        }
        let work_calls = Arc::new(AtomicUsize::new(0));
        let work = work_calls.clone();
        let running = tokio::spawn(run(coordinator.clone(), move |_| {
            let calls = work.clone();
            async move {
                calls.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(40)).await;
                Ok(())
            }
        }));
        // Tokio advances to each scheduled deadline, including delayed store IO.
        // This is a scheduling invariant, not a production latency measurement.
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert!(coordinator.is_ready());
        assert_eq!(work_calls.load(Ordering::Relaxed), 1);
        assert!(owners.iter().all(|owner| owner.is_current()));
        let max_gap = {
            let calls = store.calls.lock().unwrap();
            assert_eq!(calls.len(), count as usize + 1);
            let mut max_gap = Duration::ZERO;
            for samples in calls.values() {
                assert!(samples.len() >= 9);
                for pair in samples.windows(2) {
                    max_gap = max_gap.max(pair[1].duration_since(pair[0]));
                }
            }
            max_gap
        };
        assert!(max_gap <= Duration::from_millis(HEARTBEAT_INTERVAL_MS + 100));
        println!(
            "simulated_renewal count={count} max_gap_ms={}",
            max_gap.as_millis()
        );
        running.abort();
        assert!(running.await.unwrap_err().is_cancelled());
    }
}

#[tokio::test(start_paused = true)]
async fn stalled_owner_store_cancels_only_its_agent_without_waiting_for_housekeeping() {
    let store = DelayedStore::new(Duration::from_secs(10));
    let coordinator = coordinator(store.clone()).await;
    let owner = coordinator
        .acquire(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    let started = Instant::now();
    let healthy = coordinator
        .acquire(&AgentId("healthy".into()))
        .await
        .unwrap()
        .unwrap();
    let running = tokio::spawn(run(coordinator.clone(), |_| std::future::pending()));
    tokio::time::timeout(Duration::from_secs(6), owner.revoked())
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(6));
    assert!(
        healthy.is_current(),
        "isolated renewal cancelled the supervised healthy peer"
    );
    assert!(coordinator.is_ready());
    assert!(!*coordinator.failure_signal().borrow());
    assert!(!owner.is_current());
    assert!(owner.receiver_cancelled());
    assert!(owner
        .run(async { panic!("cancelled owner executed") })
        .await
        .is_err());
    assert_eq!(
        store
            .inner
            .owner(&owner.token.agent_id)
            .await
            .unwrap()
            .unwrap()
            .token,
        owner.token
    );
    tokio::time::sleep(Duration::from_secs(20)).await;
    healthy
        .run(store.check(&healthy.token))
        .await
        .unwrap()
        .unwrap();
    assert!(!owner.is_current());
    assert!(!running.is_finished());
    coordinator.stop_admission();
    running.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn receiver_failure_retains_its_phase_and_original_error() {
    let store = DelayedStore::new(Duration::from_millis(25));
    let coordinator = coordinator(store).await;
    let owner = coordinator
        .acquire(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    let failure = run(coordinator.clone(), |_| async {
        Err(OwnershipError::Unavailable(
            "receiver revocation was not acknowledged".into(),
        ))
    })
    .await
    .unwrap_err();
    assert_eq!(failure.phase, "receiver_housekeeping");
    assert_eq!(
        failure.error,
        OwnershipError::Unavailable("receiver revocation was not acknowledged".into())
    );
    assert!(coordinator.is_ready());
    let logs = finish_with_logs(&coordinator, Err(failure)).await;
    assert!(!coordinator.is_ready());
    assert!(!owner.is_current());
    assert!(*coordinator.failure_signal().borrow());
    assert!(logs.contains("phase=\"receiver_housekeeping\""), "{logs}");
    assert!(logs.contains("error_kind=\"unavailable\""), "{logs}");
    assert!(
        !logs.contains("receiver revocation was not acknowledged"),
        "{logs}"
    );
    assert!(logs.contains("during_drain=false"), "{logs}");
}

#[tokio::test(start_paused = true)]
async fn transient_member_heartbeat_outage_keeps_owners_until_membership_ends() {
    // Ticks at 3, 6, 9 and 12 s precede the 15 s established membership.
    // Three skips are survived when the 12 s heartbeat succeeds; after a
    // fourth, the next tick falls at the lease end and always fails.
    for unavailable in [3, 4] {
        let store = DelayedStore::new(Duration::from_millis(25));
        store
            .unavailable_heartbeats
            .store(unavailable, Ordering::SeqCst);
        let coordinator = coordinator(store.clone()).await;
        let owner = coordinator
            .acquire(&AgentId("agent".into()))
            .await
            .unwrap()
            .unwrap();
        let started = Instant::now();
        let running = tokio::spawn(run(coordinator.clone(), |_| std::future::pending()));
        if unavailable == 3 {
            tokio::time::sleep(Duration::from_secs(30)).await;
            assert!(coordinator.is_ready());
            assert!(!*coordinator.failure_signal().borrow());
            assert!(owner.is_current());
            owner.run(store.check(&owner.token)).await.unwrap().unwrap();
            assert!(!running.is_finished());
            coordinator.stop_admission();
            running.await.unwrap().unwrap();
        } else {
            let failure = running.await.unwrap().unwrap_err();
            assert_eq!(started.elapsed(), Duration::from_secs(15));
            assert_eq!(failure.phase, "ownership_maintenance");
            assert_eq!(failure.error, OwnershipError::Stale);
            assert!(*coordinator.failure_signal().borrow());
            assert!(!coordinator.is_ready());
            assert!(!owner.is_current());
        }
        assert_eq!(store.unavailable_heartbeats.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn renewal_error_is_reported_after_its_failure_signal_started_drain() {
    let store = DelayedStore::new(Duration::from_millis(25));
    store.heartbeat_delay_ms.store(10_000, Ordering::Relaxed);
    let coordinator = coordinator(store).await;
    let owner = coordinator
        .acquire(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    // Each stalled heartbeat skips its tick; membership then ends on schedule.
    let started = Instant::now();
    let result = run(coordinator.clone(), |_| std::future::pending()).await;
    assert_eq!(started.elapsed(), Duration::from_secs(15));
    assert!(*coordinator.failure_signal().borrow());
    assert!(!owner.is_current());
    // Reproduce startup's failure observer stopping admission before spawn
    // handles the already-captured renewal result.
    coordinator.stop_admission();
    let logs = finish_with_logs(&coordinator, result).await;
    assert_eq!(logs.lines().count(), 1, "{logs}");
    assert!(logs.contains("phase=\"ownership_maintenance\""), "{logs}");
    assert!(logs.contains("error_kind=\"stale\""), "{logs}");
    assert!(
        !logs.contains("ownership operation exceeded its deadline"),
        "{logs}"
    );
    assert!(logs.contains("during_drain=true"), "{logs}");
    assert!(!coordinator.is_ready());
    assert!(!owner.is_current());
}

#[tokio::test(start_paused = true)]
async fn normal_drain_does_not_publish_an_ownership_failure() {
    let store = DelayedStore::new(Duration::from_millis(25));
    let coordinator = coordinator(store).await;
    coordinator.stop_admission();
    let result = run(coordinator.clone(), |_| std::future::pending()).await;
    assert!(result.is_ok());
    assert!(finish_with_logs(&coordinator, result).await.is_empty());
    assert!(!*coordinator.failure_signal().borrow());
}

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

    // t=1,100 ms: Spawn production renewal task -> first 3,000 ms tick due at t=4,100 ms.
    tokio::time::sleep_until(t0 + Duration::from_millis(1_100)).await;
    let running = dependency.sync_scope_for_test(|| spawn(&manager));
    settle_paused_tasks().await;
    assert_eq!(store.heartbeat_attempts(), 0);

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

    // t=7,100 ms: Second legacy heartbeat starts (started >= lost) and is still in flight.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(7_100)).await;
    settle_paused_tasks().await;
    assert_eq!(h.store.heartbeat_attempts(), 2);
    assert_eq!(h.store.heartbeat_commits(), 0);
    let second_started = h.store.heartbeat_starts.lock().unwrap()[1];
    assert_eq!(second_started, h.t0 + Duration::from_millis(7_100));
    assert!(second_started >= h.lost);
    let (outer_status, outer_body) = get_readyz(&h.outer).await;
    assert_eq!(outer_status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(outer_body["status"], "not-ready");
    assert_eq!(outer_body["reason"], "store");
    assert!(h
        .coord
        .acquire(&AgentId("blocked-at-7100".into()))
        .await
        .unwrap()
        .is_none());

    // t=7,120 ms: Second legacy heartbeat commits -> membership & expiry advance, latch clears.
    tokio::time::sleep_until(h.t0 + Duration::from_millis(7_120)).await;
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
        .acquire(&AgentId("recovered-at-7120".into()))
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
