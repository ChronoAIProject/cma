use super::*;
use crate::sandbox::agent_worker_tests::lifecycle_failure_tests::fixture;
use layer2_core::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, OwnershipCoordinator, OwnershipStore,
    PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::AgentStopRequest;
use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass, RuntimeStartupProbe};
use tokio::time::Instant;

const ADAPTER_INTERVAL: Duration = Duration::from_secs(15 * 60);

async fn coordinator() -> (Arc<MemoryOwnershipStore>, Arc<OwnershipCoordinator>) {
    let store = Arc::new(MemoryOwnershipStore::default());
    let coordinator = OwnershipCoordinator::register_with_cleanup_pacing(
        store.clone(),
        Member {
            instance_id: "startup-sibling-fixture".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
        false,
    )
    .await
    .unwrap();
    (store, coordinator)
}

fn runner(
    h: &Harness,
    store: Arc<fixture::Store>,
    ownership: Option<Arc<OwnershipCoordinator>>,
    enabled: bool,
) -> Arc<AgentWorker> {
    let holder = ownership
        .as_ref()
        .map_or("startup-sibling-worker", |owner| owner.instance_id.as_str());
    AgentWorker::new(
        AgentWorkerDependencies {
            store,
            adapter: h.adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: h.registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(h.store.clone(), h.registry.clone()),
        },
        AgentWorkerConfig::new(holder, DEPLOYMENT_ID)
            .with_ownership(ownership)
            .with_startup_sibling_hold(enabled),
    )
}

async fn record_hold<S: FixtureStore>(
    h: &Harness<S>,
    worker: &AgentWorker,
    due_at: Instant,
) -> Sandbox {
    let sandbox = h
        .store
        .get_sandbox(&h.workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    assert!(runtime.boot_id.is_some());
    let result: Result<(), _> = Err(AdapterError::RuntimeStartupHold(
        RuntimeStartupFailure::new(RuntimeStartupFailureClass::ExitedBeforeServing, 3).with_probe(
            RuntimeStartupProbe {
                runtime: h.runtime.clone(),
                sandbox_id: sandbox.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                next_probe_at: due_at,
            },
        ),
    ));
    worker.observe_runtime_startup(&sandbox, Instant::now(), &result);
    sandbox
}

async fn due_startup(
    worker: &AgentWorker,
    owner: &OwnershipCoordinator,
    buckets: &[u16],
    now: SystemTime,
    limit: u16,
) -> Vec<AgentId> {
    let scope = layer2_core::agent_ownership::WorkScope {
        member_instance_id: &owner.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets,
        placement_revision: 1,
    };
    worker
        .due_work_in(now, limit, &scope)
        .await
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.id)
        .collect()
}

#[tokio::test(start_paused = true)]
async fn startup_sibling_hold_suppresses_every_closed_attempt_and_wakes_one_due_probe() {
    use super::super::startup_scheduling_tests::install_memory_startup;
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
    use layer2_core::agent_ownership::ScopedCandidate;

    let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let mut other = Harness::with_store_services_home(
        h.store.clone(),
        Arc::new(EmptyAgentSkillResolver),
        1,
        None,
        true,
    )
    .await;
    h.now = SystemTime::now();
    other.now = h.now;
    let one = h.admit("held-one", vec![]).await;
    let two = h.admit("held-two", vec![]).await;
    let healthy = other.admit("healthy", vec![]).await;
    let store = fixture::Store::new(h.store.clone());
    let (owners, owner) = coordinator().await;
    for agent in [&one, &two, &healthy] {
        owners.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    }
    h.registry.install_ownership(owner.clone());
    other.registry.install_ownership(owner.clone());
    let worker = runner(&h, store.clone(), Some(owner.clone()), true);
    install_memory_startup(&worker, h.store.clone());
    let worker_without_owner = runner(&h, store.clone(), None, true);
    let healthy_worker = runner(
        &other,
        fixture::Store::new(h.store.clone()),
        Some(owner.clone()),
        false,
    );
    install_memory_startup(&healthy_worker, h.store.clone());
    let mut buckets = vec![
        layer2_core::sandbox_shard_id(one.sandbox_id.as_str()),
        layer2_core::sandbox_shard_id(healthy.sandbox_id.as_str()),
    ];
    buckets.sort_unstable();
    buckets.dedup();
    let now = SystemTime::now();
    let queued = due_startup(&worker, &owner, &buckets, now, 4).await;
    assert!(queued.contains(&one.id) && queued.contains(&two.id));
    let one_before = h.stored(&one.id).await;
    let two_before = h.stored(&two.id).await;

    let started = Instant::now();
    // A same-operation probe must be due while the numbered StartAgent is live.
    let probe_interval = Duration::from_secs(20);
    let due_at = started + probe_interval;
    record_hold(&h, &worker, due_at).await;
    record_hold(&h, &worker_without_owner, due_at).await;
    let before = h.backend.requests().await.len();
    assert_eq!(
        due_startup(&worker, &owner, &buckets, now, 1).await,
        [healthy.id.clone()]
    );
    assert!(healthy_worker.run_one(&healthy.id, now).await.unwrap());
    assert_eq!(other.stored(&healthy.id).await.status, AgentStatus::Ready);

    // Previously queued work must be held before either ownership or startup custody.
    for _ in 0..19 {
        tokio::time::advance(Duration::from_secs(1)).await;
        owner.maintain().await.unwrap();
        owners.partition(true);
        let observed_at = now + started.elapsed();
        assert!(due_startup(&worker, &owner, &buckets, observed_at, 1)
            .await
            .is_empty());
        for held in [&one, &two] {
            assert!(!worker.run_one(&held.id, observed_at).await.unwrap());
        }
        owners.partition(false);
    }
    tokio::time::advance(Duration::from_millis(999)).await;
    owners.partition(true);
    assert!(!worker
        .run_one(&one.id, now + started.elapsed())
        .await
        .unwrap());
    let routing = DispatchRouting::fixture();
    let placement = routing.snapshot(Instant::now()).unwrap();
    let scope = placement.work_scope().unwrap();
    let queued_without_owner = ScopedCandidate {
        id: one.id.clone(),
        sandbox_id: one.sandbox_id.clone(),
        shard_id: layer2_core::sandbox_shard_id(one.sandbox_id.as_str()),
        placement_revision: scope.placement_revision,
    };
    assert_eq!(
        worker_without_owner
            .run_scheduled_outcome_in(
                &queued_without_owner,
                now + started.elapsed(),
                &LifecycleAttempt::new(Phase::Execution, Some(&one.id)),
                &routing,
            )
            .await
            .unwrap(),
        ScheduleOutcome::Idle
    );
    assert_eq!(worker.next_startup_probe(), Some(due_at));
    {
        let calls = store.calls.lock().unwrap();
        assert!(!calls.contains_key("claim_agent_work"));
        assert!(!calls.contains_key("commit_agent_work"));
    }
    assert_eq!(h.backend.requests().await.len(), before);
    assert_eq!(h.stored(&one.id).await, one_before);
    assert_eq!(h.stored(&two.id).await, two_before);
    owners.partition(false);
    for held in [&one, &two] {
        assert!(owners.owner(&held.id).await.unwrap().is_none());
    }

    tokio::time::advance(Duration::from_millis(1)).await;
    let probe_at = now + started.elapsed();
    let probe = due_startup(&worker, &owner, &buckets, probe_at, 1).await;
    let [probed] = probe.as_slice() else {
        panic!("expected one due startup probe, got {probe:?}");
    };
    assert!(probed == &one.id || probed == &two.id);
    let sibling = if probed == &one.id {
        &two_before
    } else {
        &one_before
    };
    assert!(worker.run_one(probed, probe_at).await.unwrap());
    assert_eq!(h.stored(probed).await.status, AgentStatus::Ready);
    assert_eq!(h.stored(&sibling.id).await, *sibling);
    assert_eq!(
        store.calls.lock().unwrap().get("claim_agent_work"),
        Some(&1)
    );

    // A later runtime hold cannot hide the untouched sibling's expired startup.
    let lease = h.store.startup_lease_for_test(&sibling.id).unwrap();
    let expires = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(lease.deadline_at_ms).unwrap());
    assert!(probe_at < expires);
    record_hold(&h, &worker, Instant::now() + ADAPTER_INTERVAL).await;
    assert!(due_startup(
        &worker,
        &owner,
        &buckets,
        expires - Duration::from_millis(1),
        1
    )
    .await
    .is_empty());
    assert_eq!(
        due_startup(&worker, &owner, &buckets, expires, 1).await,
        [sibling.id.clone()]
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn startup_sibling_hold_never_filters_a_new_control_or_changes_the_disabled_path() {
    use super::super::sdk_conformance_tests::ScopedBootstrap;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    for enabled in [false, true] {
        let fixture = ScopedBootstrap::with_startup_hold(client.clone(), enabled).await;
        let (h, admitted) = fixture.admit_startup_with_ready_parent().await;
        let buckets = [layer2_core::sandbox_shard_id(admitted.sandbox_id.as_str())];
        let now = SystemTime::now();
        assert_eq!(
            due_startup(&h.worker, &fixture.coordinator, &buckets, now, 1).await,
            [admitted.id.clone()]
        );
        let probe_at = Instant::now() + ADAPTER_INTERVAL;
        record_hold(h, &h.worker, probe_at).await;
        if !enabled {
            assert!(h.worker.next_startup_probe().is_none());
            assert_eq!(
                due_startup(&h.worker, &fixture.coordinator, &buckets, now, 1).await,
                [admitted.id.clone()]
            );
            fixture.database.drop().await.unwrap();
            continue;
        }
        assert_eq!(h.worker.next_startup_probe(), Some(probe_at));
        assert!(
            due_startup(&h.worker, &fixture.coordinator, &buckets, now, 1)
                .await
                .is_empty()
        );
        let before = h.stored(&admitted.id).await;
        let requests = h.backend.requests().await.len();
        let stop_at = SystemTime::now();
        h.store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&before),
                reason: AgentStopReason::Owner,
                requested_at: rfc3339_at(stop_at),
            })
            .await
            .unwrap();
        let control = h.stored(&admitted.id).await;
        let stop = control.operation_lease().expect("owner Stop is admitted");
        assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
        assert!(stop.op_fence > before.operation_fence());
        assert_eq!(
            due_startup(&h.worker, &fixture.coordinator, &buckets, stop_at, 1).await,
            [admitted.id.clone()]
        );

        h.worker.run_one(&admitted.id, stop_at).await.unwrap();
        let stopped = h.stored(&admitted.id).await;
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
        assert!(stopped.operation_lease().is_none());
        assert_eq!(stopped.operation_fence(), stop.op_fence);
        let history = h.store.agent_log(&admitted.id, 0, 100).await.unwrap();
        assert_eq!(
            history
                .iter()
                .filter(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
                .count(),
            1
        );
        assert_eq!(h.backend.requests().await.len(), requests);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn startup_sibling_hold_times_out_advisory_reads_before_acquisition_and_claim() {
    let h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let control = h.admit("timed-control", vec![]).await;
    let sibling = h.admit("verified-closed", vec![]).await;
    h.store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&control),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(h.now),
        })
        .await
        .unwrap();
    let store = fixture::Store::new(h.store.clone());
    let (owners, owner) = coordinator().await;
    let worker = runner(&h, store.clone(), Some(owner), true);
    let _ = record_hold(&h, &worker, Instant::now() + ADAPTER_INTERVAL).await;
    let before = h.stored(&control.id).await;
    let stop = before.operation_lease().expect("owner Stop is admitted");
    assert_eq!(stop.op_kind, MajorOpKind::StopAgent);
    // Only the advisory reads are delayed. The claim and post-work read use
    // the healthy store, and the held sibling can still be verified.
    store.delay_read("get_agent", 1, Duration::from_secs(2));
    store.delay_read("get_agent", 2, Duration::from_secs(2));
    let started = Instant::now();
    assert!(tokio::time::timeout(
        Duration::from_millis(350),
        worker.run_one(&control.id, h.now)
    )
    .await
    .expect("both advisory reads must time out before the control loses its slot")
    .unwrap());
    assert!(started.elapsed() >= Duration::from_millis(300));
    let current = h.stored(&control.id).await;
    assert_ne!(current.operation_lease(), Some(stop));
    assert_eq!(
        store.calls.lock().unwrap().get("claim_agent_work"),
        Some(&1)
    );
    assert_eq!(store.calls.lock().unwrap().get("get_agent"), Some(&3));
    owners.partition(true);
    assert!(!worker.run_one(&sibling.id, h.now).await.unwrap());
    assert_eq!(
        store.calls.lock().unwrap().get("claim_agent_work"),
        Some(&1)
    );
}

#[tokio::test(start_paused = true)]
async fn startup_sibling_hold_shares_one_deadline_across_agent_and_binding_reads() {
    use super::super::startup_scheduling_tests::install_memory_startup;

    let mut h = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    h.now = SystemTime::now();
    let agent = h.admit("shared-advisory-budget", vec![]).await;
    let store = fixture::Store::new(h.store.clone());
    let (owners, owner) = coordinator().await;
    owners.set_parent(agent.id.clone(), agent.sandbox_id.clone());
    h.registry.install_ownership(owner.clone());
    let worker = runner(&h, store.clone(), Some(owner), true);
    install_memory_startup(&worker, h.store.clone());
    record_hold(&h, &worker, Instant::now() + ADAPTER_INTERVAL).await;

    // run_one first reads the Agent to route it. Delay the following advisory
    // Agent read and the first advisory binding read, leaving claim storage live.
    store.delay_read("get_agent", 2, Duration::from_millis(100));
    store.delay_read("get_sandbox", 1, Duration::from_millis(100));
    let started = Instant::now();
    assert!(
        tokio::time::timeout(Duration::from_millis(180), worker.run_one(&agent.id, h.now))
            .await
            .expect("the first read must consume part of the binding check budget")
            .unwrap()
    );
    assert!(started.elapsed() >= Duration::from_millis(150));
    assert_eq!(h.stored(&agent.id).await.status, AgentStatus::Ready);
    let calls = store.calls.lock().unwrap();
    assert_eq!(calls.get("claim_agent_work"), Some(&1));
    assert!(calls.get("get_sandbox").is_some_and(|count| *count >= 1));
}
