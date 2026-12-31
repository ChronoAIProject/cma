use std::sync::atomic::AtomicBool;

use tokio::sync::Notify;

use super::super::super::test_support::{fixture_parent, MemoryOwnershipStore};
use super::super::super::{Membership, OwnershipFailure, ParentPlacement, MEMBER_LEASE_MS, PROTOCOL_VERSION};
use super::*;
use crate::agent_ownership::coordination::HeartbeatError;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: format!("http://{id}:8080"),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: 256,
    }
}

fn agent(id: &str) -> AgentId {
    AgentId(id.into())
}

async fn registered(store: &MemoryOwnershipStore, id: &str) -> bool {
    store
        .membership()
        .await
        .unwrap()
        .members
        .iter()
        .any(|member| member.instance_id == id)
}

#[tokio::test]
async fn a_prepared_member_is_invisible_and_acquires_nothing_until_activated() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = Arc::new(MemoryOwnershipStore::default());
        let starting = OwnershipCoordinator::prepare_with_policy(
            store.clone(),
            member("starting"),
            false,
            policy,
        );
        assert!(!starting.is_registered());
        assert!(!starting.is_ready());
        assert!(!registered(&store, "starting").await);
        assert!(matches!(
            starting.acquire(&agent("agent")).await,
            Err(OwnershipError::Stale)
        ));
        // Placement sees only the serving peer, so no invitation targets startup.
        let serving = OwnershipCoordinator::register(store.clone(), member("serving"))
            .await
            .unwrap();
        let membership = store.membership().await.unwrap();
        assert_eq!(
            store
                .preferred_member(&fixture_parent(&agent("agent")), &membership)
                .unwrap()
                .unwrap()
                .instance_id,
            "serving"
        );
        assert!(serving.acquire(&agent("agent")).await.unwrap().is_some());

        starting.activate().await.unwrap();
        assert!(starting.is_registered());
        assert!(starting.is_ready());
        assert!(registered(&store, "starting").await);
        // Once registered it takes its share of placement like any member.
        let membership = store.membership().await.unwrap();
        let preferred = (0..64)
            .map(|index| agent(&format!("agent-{index}")))
            .find(|id| {
                store
                    .preferred_member(&fixture_parent(id), &membership)
                    .unwrap()
                    .unwrap()
                    .instance_id
                    == "starting"
            })
            .expect("some Agent prefers the new member");
        assert!(starting.acquire(&preferred).await.unwrap().is_some());
        // Activation is idempotent once registered.
        starting.activate().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn readiness_ends_at_the_confirmed_membership_deadline() {
    let store = Arc::new(MemoryOwnershipStore::default());
    let serving = OwnershipCoordinator::prepare(store.clone(), member("serving"));
    let draining = OwnershipCoordinator::prepare(store.clone(), member("draining"));
    let dormant = OwnershipCoordinator::prepare(store, member("dormant"));
    serving.activate().await.unwrap();
    draining.activate().await.unwrap();
    draining.stop_admission();

    tokio::time::advance(Duration::from_millis(MEMBER_LEASE_MS) - Duration::from_nanos(1)).await;
    assert!(serving.is_ready());
    assert!(!serving.membership_expired());
    assert!(draining.unexpired_planned_stop());
    assert!(!dormant.membership_expired());

    tokio::time::advance(Duration::from_nanos(1)).await;
    assert!(!serving.is_ready());
    assert!(serving.membership_expired());
    assert!(!draining.unexpired_planned_stop());
    assert!(!dormant.membership_expired());
}

#[tokio::test]
async fn admission_closed_before_activation_never_registers() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = Arc::new(MemoryOwnershipStore::default());
        let coordinator = OwnershipCoordinator::prepare_with_policy(
            store.clone(),
            member("terminating"),
            false,
            policy,
        );
        coordinator.stop_admission();
        assert!(matches!(
            coordinator.activate().await,
            Err(OwnershipError::Stale)
        ));
        assert!(!registered(&store, "terminating").await);
        assert!(coordinator.begin_drain().await.is_empty());
        assert!(!registered(&store, "terminating").await);
    }
}

#[tokio::test]
async fn an_unknown_registration_outcome_fails_the_process() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let store = Arc::new(MemoryOwnershipStore::default());
        let coordinator = OwnershipCoordinator::prepare_with_policy(
            store.clone(),
            member("partitioned"),
            false,
            policy,
        );
        store.partition(true);
        assert!(matches!(
            coordinator.activate().await,
            Err(OwnershipError::Unavailable(_))
        ));
        assert!(*coordinator.failure_signal().borrow());
        store.partition(false);
        assert!(coordinator.activate().await.is_err());
        assert!(!coordinator.is_ready());
    }
}

/// Holds a successful store response until the test releases it.
struct HeldStore {
    inner: Arc<MemoryOwnershipStore>,
    hold: AtomicBool,
    miss_lifecycle_renewal: bool,
    lifecycle_reply: Option<Vec<LifecycleLeaseClaim>>,
    committed: Notify,
    resume: Notify,
}

#[async_trait::async_trait]
impl OwnershipStore for HeldStore {
    async fn register(&self, member: Member) -> Result<Membership, OwnershipError> {
        self.inner.register(member).await
    }
    async fn heartbeat(&self, id: &str, draining: bool) -> Result<Membership, OwnershipError> {
        self.inner.heartbeat(id, draining).await
    }
    async fn heartbeat_until(
        &self,
        id: &str,
        until: tokio::time::Instant,
    ) -> Result<Membership, HeartbeatError> {
        self.inner.heartbeat_until(id, until).await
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
        let acquired = self.inner.acquire(id, instance).await;
        if self.hold.swap(false, Ordering::AcqRel) {
            self.committed.notify_one();
            self.resume.notified().await;
        }
        acquired
    }
    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.inner.renew(token).await
    }
    async fn renew_lifecycle_leases(
        &self,
        _: &str,
        claims: &[LifecycleLeaseClaim],
    ) -> Result<Vec<LifecycleLeaseClaim>, OwnershipError> {
        if let Some(reply) = &self.lifecycle_reply {
            return Ok(reply.clone());
        }
        if self.miss_lifecycle_renewal {
            return Ok(Vec::new());
        }
        self.committed.notify_one();
        self.resume.notified().await;
        Ok(claims.to_vec())
    }
    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }
    async fn record_receiver_failure(
        &self,
        token: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<(), OwnershipError> {
        self.inner.record_receiver_failure(token, failure).await
    }
    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

fn startup_claim() -> LifecycleLeaseClaim {
    LifecycleLeaseClaim {
        resource: LifecycleResource::Agent,
        resource_id: "agent".into(),
        status: "starting".into(),
        lease: ActiveOpLease::successor(
            None,
            "start-agent".into(),
            MajorOpKind::StartAgent,
            "serving".into(),
            1_000,
        )
        .unwrap(),
    }
}

#[tokio::test(start_paused = true)]
async fn rollback_replaces_executing_watch_during_renewal() {
    let store = Arc::new(HeldStore {
        inner: Arc::new(MemoryOwnershipStore::default()),
        hold: AtomicBool::new(false),
        miss_lifecycle_renewal: false,
        lifecycle_reply: None,
        committed: Notify::new(),
        resume: Notify::new(),
    });
    let coordinator = OwnershipCoordinator::register(store.clone(), member("serving"))
        .await
        .unwrap();
    let executing = startup_claim();
    let active = coordinator
        .track_lifecycle_lease(executing.clone())
        .unwrap();
    let repeat = coordinator
        .track_lifecycle_lease(executing.clone())
        .unwrap();
    assert!(Arc::ptr_eq(&active, &repeat));
    let old_watch = active.subscribe();
    let renewal = tokio::spawn({
        let coordinator = coordinator.clone();
        async move { coordinator.renew_tracked_lifecycle_leases().await }
    });
    store.committed.notified().await;

    let mut rollback = executing.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    rollback.lease.lease_until_ms += 1;
    let mut shorter = rollback.clone();
    shorter.lease.lease_until_ms = executing.lease.lease_until_ms - 1;
    assert!(matches!(
        coordinator.track_lifecycle_lease(shorter),
        Err(OwnershipError::Stale)
    ));
    let mut wrong_operation = rollback.clone();
    wrong_operation.lease.op_id = "different-op".into();
    assert!(matches!(
        coordinator.track_lifecycle_lease(wrong_operation),
        Err(OwnershipError::Stale)
    ));
    let mut wrong_admission = rollback.clone();
    wrong_admission.lease = rollback
        .lease
        .reacquire_expired(rollback.lease.lease_until_ms)
        .unwrap();
    // Restore the public fields and retain the private takeover record.
    wrong_admission.lease.op_fence = rollback.lease.op_fence;
    wrong_admission.lease.lease_until_ms = rollback.lease.lease_until_ms;
    assert!(matches!(
        coordinator.track_lifecycle_lease(wrong_admission),
        Err(OwnershipError::Stale)
    ));
    assert_eq!(*old_watch.borrow(), Some(executing.clone()));
    let replacement = coordinator.track_lifecycle_lease(rollback.clone()).unwrap();
    let rollback_watch = replacement.subscribe();
    assert!(old_watch.borrow().is_none());
    let mut old_fence = rollback.clone();
    old_fence.lease.op_fence = rollback.lease.op_fence - 1;
    assert!(matches!(
        coordinator.track_lifecycle_lease(old_fence),
        Err(OwnershipError::Stale)
    ));
    assert!(matches!(
        coordinator.track_lifecycle_lease(executing),
        Err(OwnershipError::Stale)
    ));

    store.resume.notify_one();
    renewal.await.unwrap().unwrap();
    assert!(old_watch.borrow().is_none());
    assert_eq!(*rollback_watch.borrow(), Some(rollback));
}

#[tokio::test(start_paused = true)]
async fn withdrawn_lifecycle_watch_rejects_delayed_claims() {
    let store = Arc::new(HeldStore {
        inner: Arc::new(MemoryOwnershipStore::default()),
        hold: AtomicBool::new(false),
        miss_lifecycle_renewal: true,
        lifecycle_reply: None,
        committed: Notify::new(),
        resume: Notify::new(),
    });
    let coordinator = OwnershipCoordinator::register(store, member("serving"))
        .await
        .unwrap();
    let executing = startup_claim();
    let executing_registration = coordinator
        .track_lifecycle_lease(executing.clone())
        .unwrap();
    coordinator.renew_tracked_lifecycle_leases().await.unwrap();
    assert!(executing_registration.subscribe().borrow().is_none());
    assert!(matches!(
        coordinator.track_lifecycle_lease(executing.clone()),
        Err(OwnershipError::Stale)
    ));

    let mut rollback = executing.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let rollback_registration = coordinator.track_lifecycle_lease(rollback.clone()).unwrap();
    assert_eq!(
        *rollback_registration.subscribe().borrow(),
        Some(rollback.clone())
    );
    coordinator.renew_tracked_lifecycle_leases().await.unwrap();
    assert!(rollback_registration.subscribe().borrow().is_none());
    for delayed in [executing, rollback.clone()] {
        assert!(matches!(
            coordinator.track_lifecycle_lease(delayed),
            Err(OwnershipError::Stale)
        ));
    }

    let mut successor = rollback.clone();
    successor.lease = rollback
        .lease
        .reacquire_expired(rollback.lease.lease_until_ms)
        .unwrap();
    let successor_registration = coordinator
        .track_lifecycle_lease(successor.clone())
        .unwrap();
    assert_eq!(
        *successor_registration.subscribe().borrow(),
        Some(successor)
    );
    assert!(rollback_registration.subscribe().borrow().is_none());
    coordinator.renew_tracked_lifecycle_leases().await.unwrap();
    assert!(successor_registration.subscribe().borrow().is_none());
    assert!(matches!(
        coordinator.track_lifecycle_lease(rollback),
        Err(OwnershipError::Stale)
    ));
}

#[tokio::test]
async fn drain_releases_an_acquisition_that_committed_while_admission_closed() {
    for policy in [
        MaintenancePolicy::Legacy,
        MaintenancePolicy::ContainFailures,
    ] {
        let inner = Arc::new(MemoryOwnershipStore::default());
        let store = Arc::new(HeldStore {
            inner: inner.clone(),
            hold: AtomicBool::new(true),
            miss_lifecycle_renewal: false,
            lifecycle_reply: None,
            committed: Notify::new(),
            resume: Notify::new(),
        });
        let coordinator = OwnershipCoordinator::register_with_policy(
            store.clone(),
            member("draining"),
            false,
            policy,
        )
        .await
        .unwrap();
        let id = agent("late");
        let acquiring = tokio::spawn({
            let coordinator = coordinator.clone();
            let id = id.clone();
            async move { coordinator.acquire(&id).await }
        });
        store.committed.notified().await;
        assert!(inner.owner(&id).await.unwrap().is_some());

        // Drain closes admission, then waits for the in-flight acquisition.
        let draining = tokio::spawn({
            let coordinator = coordinator.clone();
            async move { coordinator.begin_drain().await }
        });
        tokio::task::yield_now().await;
        assert!(coordinator.is_draining());
        store.resume.notify_one();
        let acquired = acquiring.await.unwrap();
        match policy {
            MaintenancePolicy::Legacy => assert!(matches!(acquired, Err(OwnershipError::Stale))),
            MaintenancePolicy::ContainFailures => assert!(acquired.unwrap().is_none()),
        }
        let owned = draining.await.unwrap();
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].token.agent_id, id);
        assert!(!owned[0].is_current());

        coordinator
            .handoff(&owned[0], async { Ok(()) })
            .await
            .unwrap();
        assert!(inner.owner(&id).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn renew_due_lifecycle_leases_skips_fresh_five_second_lease_and_renews_due_claim() {
    let store = Arc::new(HeldStore {
        inner: Arc::new(MemoryOwnershipStore::default()),
        hold: AtomicBool::new(false),
        miss_lifecycle_renewal: true,
        lifecycle_reply: None,
        committed: Notify::new(),
        resume: Notify::new(),
    });
    let coordinator = OwnershipCoordinator::register(store, member("serving"))
        .await
        .unwrap();
    let wall_now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    let mut fresh = startup_claim();
    fresh.resource_id = "sbx-fresh".into();
    fresh.lease.lease_until_ms = wall_now_ms + 4_800;
    let fresh_reg = coordinator.track_lifecycle_lease(fresh.clone()).unwrap();

    let mut skewed = startup_claim();
    skewed.resource_id = "sbx-clock-skew".into();
    skewed.lease.lease_until_ms = wall_now_ms + 60_000;
    let skewed_reg = coordinator.track_lifecycle_lease(skewed).unwrap();

    let mut due = startup_claim();
    due.resource_id = "sbx-due".into();
    due.lease.lease_until_ms = wall_now_ms + 2_000;
    let due_reg = coordinator.track_lifecycle_lease(due.clone()).unwrap();

    coordinator
        .renew_due_lifecycle_leases(Duration::from_secs(3))
        .await
        .unwrap();
    // Fresh 5s lease (>3s remaining) was skipped so it was never sent to the store.
    assert_eq!(*fresh_reg.subscribe().borrow(), Some(fresh));
    // Due lease (<=3s remaining) was submitted and withdrawn by miss_lifecycle_renewal.
    assert!(due_reg.subscribe().borrow().is_none());
    assert!(skewed_reg.subscribe().borrow().is_none());
}

#[tokio::test(start_paused = true)]
async fn lifecycle_renewal_validates_all_replies_before_publishing_any() {
    let first = startup_claim();
    let mut executing = first.clone();
    executing.resource_id = "second-agent".into();
    executing.lease.deadline_at_ms = executing.lease.lease_until_ms - 100;
    let mut rollback = executing.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let mut first_reply = first.clone();
    first_reply.lease.lease_until_ms += 1;

    for (claim, advance_ms, valid) in [
        (&executing, -1, false),
        (&executing, 0, true),
        (&executing, 4_899, true),
        (&executing, 4_900, false),
        (&rollback, 4_999, true),
        (&rollback, 5_000, false),
    ] {
        let mut reply = claim.clone();
        reply.lease.lease_until_ms += advance_ms;
        let store = Arc::new(HeldStore {
            inner: Arc::new(MemoryOwnershipStore::default()),
            hold: AtomicBool::new(false),
            miss_lifecycle_renewal: false,
            lifecycle_reply: Some(vec![first_reply.clone(), reply.clone()]),
            committed: Notify::new(),
            resume: Notify::new(),
        });
        let coordinator = OwnershipCoordinator::register(store, member("serving"))
            .await
            .unwrap();
        let first_watch = coordinator.track_lifecycle_lease(first.clone()).unwrap();
        let second_watch = coordinator.track_lifecycle_lease((*claim).clone()).unwrap();
        let outcome = coordinator.renew_tracked_lifecycle_leases().await;
        if valid {
            assert_eq!(outcome, Ok(()));
            assert_eq!(*first_watch.subscribe().borrow(), Some(first_reply.clone()));
            assert_eq!(*second_watch.subscribe().borrow(), Some(reply));
        } else {
            assert_eq!(
                outcome,
                Err(OwnershipError::Invalid(
                    "lifecycle renewal returned a different claim".into(),
                ))
            );
            assert_eq!(*first_watch.subscribe().borrow(), Some(first.clone()));
            assert_eq!(*second_watch.subscribe().borrow(), Some((*claim).clone()));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn lifecycle_renewal_refuses_duplicate_foreign_and_changed_claims() {
    let claim = startup_claim();
    let mut valid = claim.clone();
    valid.lease.lease_until_ms += 1;
    let mut foreign = valid.clone();
    foreign.resource_id = "unsubmitted-agent".into();
    let mut changed = valid.clone();
    changed.lease.op_id = "different-operation".into();
    let mut changed_origin = valid.clone();
    changed_origin.lease = claim
        .lease
        .reacquire_expired(claim.lease.lease_until_ms)
        .unwrap();
    changed_origin.lease.op_fence = claim.lease.op_fence;
    changed_origin.lease.lease_until_ms = valid.lease.lease_until_ms;
    assert_eq!(
        changed_origin.lease.originating_fence(),
        claim.lease.originating_fence()
    );
    for (reply, error) in [
        (
            valid.clone(),
            "lifecycle renewal returned a different claim",
        ),
        (changed, "lifecycle renewal returned a different claim"),
        (
            changed_origin,
            "lifecycle renewal returned a different claim",
        ),
        (
            foreign,
            "lifecycle renewal returned an unsubmitted resource",
        ),
    ] {
        let store = Arc::new(HeldStore {
            inner: Arc::new(MemoryOwnershipStore::default()),
            hold: AtomicBool::new(false),
            miss_lifecycle_renewal: false,
            lifecycle_reply: Some(vec![valid.clone(), reply]),
            committed: Notify::new(),
            resume: Notify::new(),
        });
        let coordinator = OwnershipCoordinator::register(store, member("serving"))
            .await
            .unwrap();
        let watch = coordinator.track_lifecycle_lease(claim.clone()).unwrap();
        assert_eq!(
            coordinator.renew_tracked_lifecycle_leases().await,
            Err(OwnershipError::Invalid(error.into()))
        );
        assert_eq!(*watch.subscribe().borrow(), Some(claim.clone()));
    }
}

#[tokio::test(start_paused = true)]
async fn slow_grant_heartbeat_keeps_the_member_live_for_the_next_maintenance() {
    use crate::agent_ownership::coordination::MaintenanceStep;

    // This short lease forces a grant refresh at 1650 ms.
    let ttl = 3_600_i64;
    let view = |now_ms, expires_at_ms| Membership {
        now_ms,
        members: vec![Member {
            expires_at_ms,
            ..member("local")
        }],
    };
    let store = membership_test_support::SampleStore::new(view(0, ttl));
    let coordinator = OwnershipCoordinator::register_with_policy(
        store.clone(),
        member("local"),
        false,
        MaintenancePolicy::ContainFailures,
    )
    .await
    .unwrap();

    // A receiver needs 2 s of placement validity. Its heartbeat writes at
    // 1650 ms and the subsequent membership read starts at 3400 ms.
    tokio::time::advance(Duration::from_millis(1650)).await;
    let reply = store.enqueue();
    let mut grant = Box::pin(coordinator.refresh_placement_for_grant(Duration::from_secs(2)));
    assert!(futures_util::poll!(&mut grant).is_pending());
    // A placement-only read publishes while the grant heartbeat is in flight.
    tokio::time::advance(Duration::from_millis(750)).await;
    *store.next_view.lock().unwrap() = Some((Duration::ZERO, view(2400, ttl)));
    coordinator.refresh_membership_view().await.unwrap();
    tokio::time::advance(Duration::from_millis(1000)).await;
    let read_started = Instant::now();
    *store.heartbeat_read_started.lock().unwrap() = Some(read_started);
    tokio::time::advance(Duration::from_millis(25)).await;
    reply.send(view(3400, 1650 + ttl)).unwrap();
    let published = grant.await.unwrap();

    // At 3550 ms both the original and the renewed store lease are live.
    // An expiry projected from the start of the write would be 3500 ms.
    tokio::time::advance(Duration::from_millis(125)).await;
    store.enqueue().send(view(3550, 3550 + ttl)).unwrap();
    let result = coordinator.maintain_step().await;
    assert!(
        matches!(result, Ok(MaintenanceStep::Confirmed { .. })),
        "the next maintenance must serve the still-live member"
    );
    assert!(coordinator.is_ready());
    assert_eq!(published.sample_started_at, read_started);
    assert_eq!(
        published.valid_until,
        read_started + Duration::from_millis(1850)
    );
}
