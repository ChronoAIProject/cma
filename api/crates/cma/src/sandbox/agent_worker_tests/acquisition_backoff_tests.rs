use super::*;
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::sandbox::agent_scheduler::AgentScheduler;
use layer2_core::agent_ownership::{
    HeartbeatError, Membership, OwnershipError, OwnershipLease, OwnershipToken, ParentPlacement,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    AgentStopRequest, AgentWorkDiscovery, StartupWorkFilter, MAX_PAGE_SIZE,
};
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use tokio::time::Instant;

#[path = "acquisition_backoff_fixture.rs"]
mod scoped_fixture;
pub(in crate::sandbox::agent_worker_tests) use scoped_fixture::memory_startup_persistence;

struct AcquisitionFault {
    inner: MemoryOwnershipStore,
    targets: BTreeSet<AgentId>,
    stale: AtomicBool,
    attempts: Mutex<Vec<(AgentId, Instant)>>,
}

#[async_trait::async_trait]
impl OwnershipStore for AcquisitionFault {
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
        let target = self
            .placement_target(id)
            .await?
            .ok_or(OwnershipError::Stale)?;
        self.acquire_target(&target, instance).await
    }

    async fn placement_target(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        self.inner.placement_target(id).await
    }

    fn parent_placement(&self) -> Option<&dyn ParentPlacement> {
        self.inner.parent_placement()
    }

    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        let id = &target.agent_id;
        if self.targets.contains(id) {
            self.attempts
                .lock()
                .unwrap()
                .push((id.clone(), Instant::now()));
            if self.stale.load(Ordering::SeqCst) {
                return Err(OwnershipError::Stale);
            }
        }
        self.inner.acquire_target(target, instance).await
    }

    async fn renew(&self, token: &OwnershipToken) -> Result<OwnershipLease, OwnershipError> {
        self.inner.renew(token).await
    }

    async fn release(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.release(token).await
    }

    async fn check(&self, token: &OwnershipToken) -> Result<(), OwnershipError> {
        self.inner.check(token).await
    }
}

async fn fault(
    h: &Harness,
    store: Arc<fixture::Store>,
    targets: &[Agent],
    healthy: Option<&Agent>,
) -> (
    Arc<AgentWorker>,
    Arc<OwnershipCoordinator>,
    Arc<AcquisitionFault>,
) {
    let inner = MemoryOwnershipStore::at_fixed_time(1);
    for agent in targets.iter().chain(healthy) {
        inner.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    }
    let ownership = Arc::new(AcquisitionFault {
        inner,
        targets: targets.iter().map(|agent| agent.id.clone()).collect(),
        stale: AtomicBool::new(true),
        attempts: Mutex::default(),
    });
    let coordinator = OwnershipCoordinator::register(
        ownership.clone(),
        Member {
            instance_id: "stale-acquisition-fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 16,
        },
    )
    .await
    .unwrap();
    let worker = runner(h, store.clone(), Some(coordinator.clone()));
    worker
        .install_agent_persistence(
            scoped_fixture::effects(store.inner.clone(), targets),
            memory_startup_persistence(store.inner.clone()),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    (worker, coordinator, ownership)
}

fn routing(coordinator: &Arc<OwnershipCoordinator>) -> DispatchRouting {
    let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
    let membership = coordinator.subscribe_membership().borrow().clone();
    router
        .replace_membership(&membership, Instant::now())
        .unwrap();
    DispatchRouting::new(coordinator.clone(), router)
}

async fn live_clock_harness() -> Harness {
    let mut harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    harness.now = SystemTime::now();
    harness
}

async fn admit_cooled_page(harness: &Harness) -> Vec<Agent> {
    let page_size = usize::from(MAX_PAGE_SIZE);
    let mut agents = Vec::with_capacity(page_size);
    while agents.len() < page_size {
        let mut source = live_clock_harness().await;
        let mut sandbox = source
            .store
            .get_sandbox(&source.workspace.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        sandbox.name = format!("cooled-page-{:03}", agents.len());
        let capacity = usize::from(sandbox.limits.max_agents_per_workspace);
        harness.store.create_sandbox(sandbox).await.unwrap();
        harness
            .store
            .create_workspace(source.workspace.clone())
            .await
            .unwrap();

        source.store = harness.store.clone();
        // All cooled Agents sort before the independently usable runtime's work.
        source.now = harness.now - Duration::from_secs(1);
        let end = (agents.len() + capacity).min(page_size);
        for index in agents.len()..end {
            agents.push(
                source
                    .admit(&format!("scheduler-agent-{index:03}"), vec![])
                    .await,
            );
        }
    }
    agents.sort_by(|left, right| left.id.cmp(&right.id));
    agents
}

#[tokio::test(start_paused = true)]
async fn repeated_stale_acquisition_is_bounded_and_the_same_work_completes() {
    let h = live_clock_harness().await;
    let admitted = h.admit("repeated-stale-acquisition", vec![]).await;
    let pending = h.stored(&admitted.id).await;
    assert_eq!(
        pending
            .operation_lease()
            .expect("admitted startup lease")
            .op_kind,
        MajorOpKind::StartAgent
    );
    let healthy = h.admit("independent-agent", vec![]).await;
    let (worker, coordinator, ownership) = fault(
        &h,
        fixture::Store::new(h.store.clone()),
        std::slice::from_ref(&pending),
        Some(&healthy),
    )
    .await;
    let start = Instant::now();
    let attempt = LifecycleAttempt::new(Phase::Execution, Some(&pending.id));
    let failed_at = [0, 1, 3, 7, 15, 31, 61, 91];
    for second in 0..=121 {
        if second != 0 {
            tokio::time::advance(Duration::from_secs(1)).await;
        }
        if second % 5 == 0 {
            coordinator.maintain().await.unwrap();
        }
        // Acquisition pacing uses paused Tokio time. Numbered custody uses the store's wall clock.
        let now = SystemTime::now();
        let view = routing(&coordinator).snapshot(Instant::now()).unwrap();
        let scope = view.work_scope().unwrap();
        let due = worker.due_work_in(now, 100, &scope).await.unwrap();
        assert_eq!(
            due.iter().any(|candidate| candidate.id == pending.id),
            failed_at.contains(&second) || second == 121
        );
        if second == 2 {
            assert!(due.iter().any(|candidate| candidate.id == healthy.id));
            assert!(worker.run_scheduled(&healthy.id, now).await.unwrap());
            assert_eq!(h.stored(&healthy.id).await.status, AgentStatus::Ready);
        }
        if second == 92 {
            ownership.stale.store(false, Ordering::SeqCst);
        }
        let result = worker
            .run_scheduled_observed(&pending.id, now, &attempt)
            .await;
        if failed_at.contains(&second) {
            let refused = result.unwrap_err();
            assert_eq!(refused.observation.origin, Origin::OwnershipAcquire);
            assert_eq!(refused.observation.cause_class, CauseClass::OwnershipStale);
        } else {
            assert_eq!(result.unwrap(), second == 121);
        }
        if second < 121 {
            assert_eq!(h.stored(&pending.id).await, pending);
        }
    }
    assert_eq!(h.stored(&pending.id).await.status, AgentStatus::Ready);
    let timings: Vec<_> = ownership
        .attempts
        .lock()
        .unwrap()
        .iter()
        .map(|(_, time)| time.duration_since(start).as_millis())
        .collect();
    assert_eq!(
        timings,
        [0, 1000, 3000, 7000, 15000, 31000, 61000, 91000, 121000]
    );
}

#[tokio::test(start_paused = true)]
async fn a_fresh_stop_bypasses_background_backoff_and_retries_at_the_control_cap() {
    let h = live_clock_harness().await;
    let pending = h.admit("stop-during-acquisition-backoff", vec![]).await;
    let (worker, _, ownership) = fault(
        &h,
        fixture::Store::new(h.store.clone()),
        std::slice::from_ref(&pending),
        None,
    )
    .await;
    for _ in 0..2 {
        assert_eq!(
            worker.run_scheduled(&pending.id, h.now).await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert!(!worker.run_scheduled(&pending.id, h.now).await.unwrap());
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&pending),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(h.now),
        })
        .await
        .unwrap();
    let stopping = h.stored(&pending.id).await;
    assert_eq!(stopping.status, AgentStatus::Stopping);
    let stop = stopping.operation_lease().expect("admitted Stop lease");
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    assert_eq!(
        worker.run_scheduled(&pending.id, h.now).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(ownership.attempts.lock().unwrap().len(), 3);

    let mut elapsed = 0;
    for (seconds, attempts) in [(1, 3), (2, 4), (5, 4), (6, 5), (9, 5), (10, 6)] {
        tokio::time::advance(Duration::from_secs(seconds - elapsed)).await;
        elapsed = seconds;
        let at = SystemTime::now();
        let result = worker.run_scheduled(&pending.id, at).await;
        if matches!(seconds, 2 | 6 | 10) {
            assert_eq!(result, Err(SandboxStoreError::Conflict));
        } else {
            assert!(!result.unwrap());
        }
        assert_eq!(ownership.attempts.lock().unwrap().len(), attempts);
    }
    assert_eq!(h.stored(&pending.id).await, stopping);
}

#[tokio::test(start_paused = true)]
async fn discovery_dispatches_ready_controls_before_slow_startups() {
    let h = live_clock_harness().await;
    let control = h.admit("ready-stop", vec![]).await;
    let startup = h.admit("slow-startup", vec![]).await;
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&control),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(h.now),
        })
        .await
        .unwrap();
    let store = fixture::Store::new(h.store.clone());
    store.delay_read("due_agent_work", 1, Duration::from_secs(6));
    let (worker, coordinator, _) = fault(
        &h,
        store.clone(),
        std::slice::from_ref(&control),
        Some(&startup),
    )
    .await;
    let view = routing(&coordinator).snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let started = Instant::now();
    let due = crate::worker_supervision::discover(
        None,
        worker.due_work_in(SystemTime::now(), MAX_PAGE_SIZE, &scope),
        SandboxStoreError::Unavailable("discovery deadline".into()),
    )
    .await
    .unwrap();
    assert_eq!(Instant::now(), started);
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, control.id);

    let due = worker
        .due_work_in(SystemTime::now(), 1, &scope)
        .await
        .unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, startup.id);
}

#[tokio::test(start_paused = true)]
async fn scheduler_skips_a_full_cooled_page_and_runs_healthy_work_and_fresh_control() {
    let h = live_clock_harness().await;
    let cooled = admit_cooled_page(&h).await;
    let healthy = h.admit("scheduler-healthy-agent", vec![]).await;
    // The store initializes unclaimed startup leases with its wall clock.
    let now = SystemTime::now();
    let control = cooled.last().unwrap();
    let store = fixture::Store::new(h.store.clone());
    let (worker, coordinator, ownership) = fault(&h, store.clone(), &cooled, Some(&healthy)).await;
    let routing = routing(&coordinator);
    let view = routing.snapshot(Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let page = h
        .store
        .due_in(
            &scope,
            now,
            None,
            MAX_PAGE_SIZE,
            AgentWorkDiscovery::new(&BTreeSet::new(), StartupWorkFilter::All),
        )
        .await
        .unwrap();
    let full_page: Vec<_> = cooled.iter().map(|agent| agent.id.clone()).collect();
    assert_eq!(
        page.candidates
            .into_iter()
            .map(|candidate| candidate.id)
            .collect::<Vec<_>>(),
        full_page
    );
    assert!(
        page.next.is_some(),
        "the healthy Agent is beyond the first page"
    );
    for agent in &cooled {
        for _ in 0..2 {
            assert_eq!(
                worker.run_scheduled(&agent.id, now).await,
                Err(SandboxStoreError::Conflict)
            );
        }
    }
    store.agent_reads.lock().unwrap().clear();

    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(control),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();

    let (shutdown, signal) = tokio::sync::watch::channel(false);
    let started = Instant::now();
    let scheduler =
        AgentScheduler::new(worker, Arc::new(tokio::sync::Notify::new()), routing).spawn(signal);
    for _ in 0..200 {
        if h.stored(&healthy.id).await.status == AgentStatus::Ready
            && ownership.attempts.lock().unwrap().len() > usize::from(MAX_PAGE_SIZE) * 2
        {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(Instant::now(), started);
    assert_eq!(h.stored(&healthy.id).await.status, AgentStatus::Ready);
    let unchanged: BTreeSet<_> = cooled
        .iter()
        .filter(|agent| agent.id != control.id)
        .map(|agent| &agent.id)
        .collect();
    assert!(store
        .agent_reads
        .lock()
        .unwrap()
        .iter()
        .all(|id| !unchanged.contains(id)));
    assert_eq!(
        ownership.attempts.lock().unwrap().len(),
        usize::from(MAX_PAGE_SIZE) * 2 + 1
    );
    assert_eq!(
        ownership.attempts.lock().unwrap().last().unwrap().0,
        control.id
    );

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}
