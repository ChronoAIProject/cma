use super::*;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, AgentPlacementTarget, HeartbeatError, MaintenancePolicy,
    Membership, OwnershipLease, OwnershipStore, OwnershipToken, ParentPlacement, RenewalBatch,
    DEFAULT_MAX_OWNED_AGENTS,
};
use std::sync::atomic::AtomicUsize;
use tokio::sync::oneshot;

#[path = "containment_tests.rs"]
mod containment;
#[path = "receiver_fairness_tests.rs"]
mod receiver_fairness;

struct DelayedStore {
    inner: Arc<MemoryOwnershipStore>,
    delay: Duration,
    heartbeat_delay_ms: AtomicUsize,
    held_heartbeat: Mutex<Option<oneshot::Sender<(Membership, oneshot::Sender<Membership>)>>>,
    held_batch:
        Mutex<Option<oneshot::Sender<oneshot::Sender<Result<RenewalBatch, OwnershipError>>>>>,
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
            held_heartbeat: Mutex::default(),
            held_batch: Mutex::default(),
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

impl DelayedStore {
    async fn observed_heartbeat(
        &self,
        id: &str,
        draining: bool,
        until: Option<tokio::time::Instant>,
    ) -> Result<Membership, HeartbeatError> {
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
            return Err(OwnershipError::Unavailable("heartbeat refused".into()).into());
        }
        let membership = match until {
            Some(until) => self.inner.heartbeat_until(id, until).await?,
            None => self.inner.heartbeat(id, draining).await?,
        };
        self.record_heartbeat_commit(id, &membership);
        let held = self.held_heartbeat.lock().unwrap().take();
        if let Some(entered) = held {
            let (release, reply) = oneshot::channel();
            entered.send((membership, release)).unwrap();
            return Ok(reply.await.unwrap());
        }
        Ok(membership)
    }

    fn record_heartbeat_commit(&self, id: &str, membership: &Membership) {
        let expiry = membership
            .members
            .iter()
            .find(|member| member.instance_id == id)
            .expect("heartbeat membership must contain the renewed member")
            .expires_at_ms;
        self.heartbeat_completions
            .lock()
            .unwrap()
            .push((Instant::now(), Ok(expiry)));
    }
}

#[async_trait::async_trait]
impl OwnershipStore for DelayedStore {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        self.observed_heartbeat(id, draining, None)
            .await
            .map_err(HeartbeatError::into_ownership_error)
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        if tokio::time::Instant::now() >= until {
            return Err(HeartbeatError::Deadline);
        }
        tokio::time::timeout_at(until, self.observed_heartbeat(id, false, Some(until)))
            .await
            .map_err(|_| HeartbeatError::Deadline)?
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
    fn supports_batch_renewal(&self) -> bool {
        true
    }
    async fn renew_batch(&self, tokens: &[OwnershipToken]) -> Result<RenewalBatch, OwnershipError> {
        let held = self.held_batch.lock().unwrap().take();
        if let Some(entered) = held {
            assert_eq!(tokens.len(), 1);
            let (release, reply) = oneshot::channel();
            entered.send(release).unwrap();
            let result = reply.await.unwrap();
            self.record("held batch returned");
            return result;
        }
        // One store call renews the full batch, including at maximum capacity.
        tokio::time::sleep(self.delay).await;
        self.record("batch");
        let mut leases = Vec::with_capacity(tokens.len());
        for token in tokens {
            self.record(token.agent_id.as_str());
            leases.push(self.inner.renew(token).await?);
        }
        Ok(RenewalBatch::Committed(leases))
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
    async fn renew_lifecycle_leases(
        &self,
        _member: &str,
        claims: &[layer2_core::agent_ownership::LifecycleLeaseClaim],
    ) -> Result<Vec<layer2_core::agent_ownership::LifecycleLeaseClaim>, OwnershipError> {
        let now_ms = self.inner.membership().await?.now_ms;
        Ok(claims
            .iter()
            .filter_map(|claim| {
                let renewed = claim.lease.renew(now_ms)?;
                Some(layer2_core::agent_ownership::LifecycleLeaseClaim {
                    lease: renewed,
                    ..claim.clone()
                })
            })
            .collect())
    }
}

async fn coordinator(store: Arc<DelayedStore>) -> Arc<OwnershipCoordinator> {
    OwnershipCoordinator::register(store, test_member())
        .await
        .unwrap()
}

fn test_member() -> Member {
    Member {
        instance_id: "manager".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "http://manager:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    }
}

#[tokio::test(start_paused = true)]
async fn heartbeat_observation_requires_the_renewed_member() {
    let store = DelayedStore::new(Duration::ZERO);
    let _coordinator = coordinator(store.clone()).await;
    let mut membership = store.heartbeat("manager", false).await.unwrap();
    let expiry = store.member_expiry("manager").await;
    assert_eq!(store.heartbeat_completions.lock().unwrap()[0].1, Ok(expiry));
    assert_eq!(store.heartbeat_commits(), 1);

    membership
        .members
        .retain(|member| member.instance_id != "manager");
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.record_heartbeat_commit("manager", &membership);
    }));
    let panic = outcome.expect_err("a missing member cannot count as a heartbeat");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied());
    assert_eq!(
        message,
        Some("heartbeat membership must contain the renewed member")
    );
    assert_eq!(store.heartbeat_commits(), 1);
}

#[tokio::test(start_paused = true)]
async fn stalled_housekeeping_does_not_delay_member_or_owner_renewals_at_capacity() {
    for count in [1, 10, 50, DEFAULT_MAX_OWNED_AGENTS] {
        let store = DelayedStore::new(Duration::from_millis(25));
        let coordinator = OwnershipCoordinator::prepare_with_policy_options(
            store.clone(),
            test_member(),
            false,
            MaintenancePolicy::Legacy,
            true,
        );
        coordinator.activate().await.unwrap();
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
            assert_eq!(calls.len(), count as usize + 2);
            for owner in &owners {
                assert_eq!(calls[owner.token.agent_id.as_str()], calls["batch"]);
            }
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
    use layer2_core::agent_ownership::DEFAULT_LEASE_MS;

    // The memory store uses the owner lease for membership. Let only the
    // last pre-expiry heartbeat succeed, then refuse that heartbeat too.
    let ticks = ((DEFAULT_LEASE_MS - 1) / HEARTBEAT_INTERVAL_MS) as usize;
    let lease = Duration::from_millis(DEFAULT_LEASE_MS);
    for unavailable in [ticks - 1, ticks] {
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
        if unavailable < ticks {
            tokio::time::sleep(lease * 2).await;
            assert!(coordinator.is_ready());
            assert!(!*coordinator.failure_signal().borrow());
            assert!(owner.is_current());
            owner.run(store.check(&owner.token)).await.unwrap().unwrap();
            assert!(!running.is_finished());
            coordinator.stop_admission();
            tokio::time::timeout(lease, running)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        } else {
            let failure = tokio::time::timeout(lease * 2, running)
                .await
                .expect("membership expiry must stop the renewal loop")
                .unwrap()
                .unwrap_err();
            assert_eq!(started.elapsed(), lease);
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
async fn planned_stop_and_serving_expiry_preserve_the_first_outcome() {
    for expiry_first in [false, true] {
        let store = DelayedStore::new(Duration::ZERO);
        let coord = OwnershipCoordinator::prepare_with_policy_options(
            store.clone(),
            test_member(),
            false,
            MaintenancePolicy::Legacy,
            true,
        );
        coord.activate().await.unwrap();
        let owner = coord
            .acquire(&AgentId("owned".into()))
            .await
            .unwrap()
            .unwrap();
        let owner_until = owner.established_deadline().unwrap();
        let manager = AgentManager::for_test(
            coord.clone(),
            Arc::new(layer2_core::sandbox::store::InMemorySandboxStore::default()),
            Arc::new(LiveAgentRegistry::default()),
        );
        let confirmed = *manager.state.confirmed_ownership.lock().unwrap();
        let mut membership = coord.subscribe_membership();
        let member_until = confirmed_membership_view(&membership).1;
        let mut failed = coord.failure_signal();
        if expiry_first {
            // The established member deadline must win over the store call timeout.
            tokio::time::sleep_until(
                member_until - Duration::from_millis(HEARTBEAT_INTERVAL_MS + 100),
            )
            .await;
        }
        let (entered, held) = oneshot::channel();
        *store.held_heartbeat.lock().unwrap() = Some(entered);
        let running = spawn(&manager);
        let (receipt, release) = held.await.unwrap();
        assert_eq!(store.heartbeat_commits(), 1);
        assert!(coord.is_ready());
        if expiry_first {
            tokio::time::sleep_until(member_until).await;
            failed.wait_for(|failed| *failed).await.unwrap();
            assert!(!coord.is_draining());
            coord.stop_admission();
            assert_eq!(running.await.unwrap(), Err(()));
            assert!(manager.state.failed_by_expiry.load(Ordering::Acquire));
            assert!(owner.established_deadline().is_none());
        } else {
            // Both the successful reply and the stop observer are ready on the same poll.
            coord.stop_admission();
            assert!(matches!(
                *membership.borrow_and_update(),
                MembershipUpdate::Unavailable { .. }
            ));
            release.send(receipt).unwrap();
            assert_eq!(running.await.unwrap(), Ok(()));
            assert!(!*failed.borrow());
            assert!(!membership.has_changed().unwrap());
            assert_eq!(owner.established_deadline(), Some(owner_until));
        }
        assert_eq!(*manager.state.confirmed_ownership.lock().unwrap(), confirmed);
    }
}

#[tokio::test(start_paused = true)]
async fn short_membership_receipt_skips_the_batch_without_extending_owners() {
    let store = DelayedStore::new(Duration::ZERO);
    let coord = OwnershipCoordinator::prepare_with_policy_options(
        store.clone(),
        test_member(),
        false,
        MaintenancePolicy::ContainFailures,
        true,
    );
    coord.activate().await.unwrap();
    let id = AgentId("owned".into());
    let owner = coord.acquire(&id).await.unwrap().unwrap();
    let lease = store.owner(&id).await.unwrap().unwrap();
    let (heartbeat, held) = oneshot::channel();
    *store.held_heartbeat.lock().unwrap() = Some(heartbeat);
    let (result, ()) = tokio::join!(coord.maintain_step(), async {
        let (mut receipt, release) =
            tokio::time::timeout_at(owner.established_deadline().unwrap(), held)
                .await
                .expect("heartbeat must start while the owner is live")
                .unwrap();
        receipt.members[0].expires_at_ms = receipt.now_ms + 1_000;
        release.send(receipt).unwrap();
    });
    assert!(matches!(
        result.unwrap(),
        layer2_core::agent_ownership::MaintenanceStep::Confirmed { .. }
    ));
    assert!(coord.is_ready());
    assert!(owner.receiver_cancelled());
    assert!(!store.calls.lock().unwrap().contains_key("batch"));
    assert_eq!(store.owner(&id).await.unwrap().unwrap(), lease);
}

#[tokio::test(start_paused = true)]
async fn membership_expiry_precedes_a_simultaneous_batch_error_without_stop() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        for response in [
            Err(OwnershipError::Invalid("rejected batch".into())),
            Err(OwnershipError::IncompatibleProtocol),
            Ok(RenewalBatch::Committed(Vec::new())), // Omits the one submitted token.
        ] {
            let store = DelayedStore::new(Duration::ZERO);
            let coord = OwnershipCoordinator::prepare_with_policy_options(
                store.clone(),
                test_member(),
                false,
                policy,
                true,
            );
            coord.activate().await.unwrap();
            let owner = coord
                .acquire(&AgentId("owned".into()))
                .await
                .unwrap()
                .unwrap();
            let manager = AgentManager::for_test(
                coord.clone(),
                Arc::new(layer2_core::sandbox::store::InMemorySandboxStore::default()),
                Arc::new(LiveAgentRegistry::default()),
            );
            let (heartbeat, held_heartbeat) = oneshot::channel();
            let (batch, held_batch) = oneshot::channel();
            *store.held_heartbeat.lock().unwrap() = Some(heartbeat);
            *store.held_batch.lock().unwrap() = Some(batch);
            let owner_until = owner.established_deadline().unwrap();
            let running = spawn(&manager);
            let (mut receipt, release) = tokio::time::timeout_at(owner_until, held_heartbeat)
                .await
                .expect("heartbeat must start while the owner is live")
                .unwrap();
            // Leave room for the contained batch and its heartbeat retry
            // reserve, but expire membership before the original owner lease.
            receipt.members[0].expires_at_ms = receipt.now_ms + 3_600;
            release.send(receipt).unwrap();

            let release = tokio::time::timeout_at(owner_until, held_batch)
                .await
                .expect("batch renewal must start while the owner is live")
                .unwrap();
            let member_until = confirmed_membership_view(&coord.subscribe_membership()).1;
            assert!(coord.is_ready());
            assert!(owner.established_deadline().unwrap() > member_until);
            // On this single thread advance moves the clock before yielding.
            // The ready store reply and member expiry reach the same supervisor poll.
            release.send(response).unwrap();
            tokio::time::advance(member_until - Instant::now()).await;

            let result = tokio::time::timeout_at(owner_until, running)
                .await
                .expect("membership expiry must end renewal before owner expiry")
                .unwrap();
            assert_eq!(result, Err(()));
            assert_eq!(store.calls.lock().unwrap()["held batch returned"].len(), 1);
            assert!(!coord.is_draining());
            assert!(coord.membership_expired());
            assert!(*coord.failure_signal().borrow());
            // The real supervisor sets this only for Stale at an expired membership.
            assert!(manager.state.failed_by_expiry.load(Ordering::Acquire));
        }
    }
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

#[tokio::test(start_paused = true)]
async fn lifecycle_lease_reclaimed_with_under_three_seconds_remaining_renews_before_expiry() {
    use layer2_core::agent_ownership::{LifecycleLeaseClaim, LifecycleResource};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let store = DelayedStore::new(Duration::from_millis(25));
    let coordinator = coordinator(store.clone()).await;
    let running = tokio::spawn(run(coordinator.clone(), |_| std::future::pending()));

    // Register right after a tick boundary with 2.7s left on a 5s lease (the
    // exact re-claim window after a retry that a 3s tick missed).
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let now_ms = store.inner.membership().await.unwrap().now_ms;
    let initial = ActiveOpLease::successor(
        None,
        "op-retry-reclaim".into(),
        MajorOpKind::ProvisionSandbox,
        "manager".into(),
        now_ms - 2_300,
    )
    .unwrap();
    let initial_expiry = initial.lease_until_ms;
    let tracked = coordinator
        .track_lifecycle_lease(LifecycleLeaseClaim {
            resource: LifecycleResource::Sandbox,
            resource_id: "sbx-reclaim".into(),
            status: "provisioning".into(),
            lease: initial,
        })
        .unwrap();

    // Advance 2.5s (still before initial_expiry at +2.7s); renewal must have extended it.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let observed = tracked
        .subscribe()
        .borrow()
        .clone()
        .expect("tracked lifecycle lease must remain confirmed");
    assert!(
        observed.lease.lease_until_ms > initial_expiry,
        "expected renewal before initial expiry ({initial_expiry}), got {}",
        observed.lease.lease_until_ms
    );

    coordinator.stop_admission();
    running.await.unwrap().unwrap();
}

include!("tests/readiness_latch.rs");
