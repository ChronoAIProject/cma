use super::*;
use crate::background::{BackgroundBudget, BackgroundWork};
use crate::sandbox::binding_lifecycle_test_support::ConnectionSweep;
use std::time::Duration;
use tokio::sync::Notify;

#[path = "owner_page_tests.rs"]
mod owner_page;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_replay_spanning_five_seconds_keeps_original_conversation() {
    use crate::sandbox::binding_lifecycle_test_support::OnDemandAttachments;
    use layer2_core::sandbox::{AgentRuntimeRegistry, AgentRuntimeTarget};

    let (client, name) = database("retained_replay").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = retained_connection_agent(&fixture, "001_replay", AgentStatus::Ready).await;
    let fast = retained_connection_agent(&fixture, "002_fast", AgentStatus::Ready).await;
    let (store, owner) = manager(&fixture, "replay-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(owner.clone());
    let adapter = Arc::new(ReconnectAdapter {
        replay_delay: Some((
            format!("runtime-{}", agent.sandbox_id),
            Duration::from_millis(5_250),
        )),
        ..Default::default()
    });
    let demand = Arc::new(OnDemandAttachments::new(Arc::new(Notify::new())));
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry: registry.clone(),
        },
        AgentWorkerConfig::new("replay-owner", "replay-owner")
            .with_ownership(Some(owner.clone()))
            .with_lazy_idle_attachments(demand.clone()),
    );
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "replay-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let target = AgentRuntimeTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    };
    let authority = owner.acquire(&agent.id).await.unwrap().unwrap();
    authority
        .run(registry.recover_missing_attachment(&target))
        .await
        .unwrap();
    assert!(demand.is_requested(&agent.id));
    demand.request(&fast.id);
    for expected in [2, 0] {
        let reconcile = connections.reconcile_in(&scope, SystemTime::now());
        tokio::pin!(reconcile);
        let started = tokio::time::Instant::now();
        let installed = loop {
            tokio::select! {
                result = &mut reconcile => break result.unwrap(),
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    owner.maintain().await.unwrap();
                    if started.elapsed() >= Duration::from_secs(3) {
                        assert_recording(&registry, &fast);
                    }
                }
            }
        };
        assert_eq!(installed, expected);
        assert_recording(&registry, &agent);
        assert!(records_under(&registry, &agent, &authority.token));
        assert!(!demand.is_requested(&agent.id));
        assert_recording(&registry, &fast);
        assert!(!demand.is_requested(&fast.id));
        assert_eq!(adapter.streams.lock().unwrap().len(), 2);
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(&agent)
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_handshake_drains_a_full_journal_before_publishing_the_receiver() {
    let (client, name) = database("retained_open_drain").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let agent = retained_connection_agent(&fixture, "001_drain", AgentStatus::Ready).await;
    let (store, owner) = manager(&fixture, "drain-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(owner.clone());
    let stream = uuid::Uuid::new_v4();
    let adapter = Arc::new(ReconnectAdapter {
        replay_stream: Some(stream),
        ..Default::default()
    });
    let mut config =
        AgentWorkerConfig::new("drain-owner", "drain-owner").with_ownership(Some(owner.clone()));
    config.open_timeout = Duration::from_secs(2);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry: registry.clone(),
        },
        config,
    );
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "drain-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let authority = owner.acquire(&agent.id).await.unwrap().unwrap();
    for expected in [1, 0] {
        assert_eq!(
            connections
                .reconcile_in(&scope, SystemTime::now())
                .await
                .unwrap(),
            expected
        );
        assert_recording(&registry, &agent);
        assert!(records_under(&registry, &agent, &authority.token));
        assert_eq!(adapter.streams.lock().unwrap().len(), 1);
        let current = store
            .read_runtime_attachment(&authority.token, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.attachment.stream_id, Some(stream));
        assert_eq!(current.agent.conversation, agent.conversation);
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn rejected_reconnect_does_not_block_a_later_requested_attachment() {
    use crate::sandbox::binding_lifecycle_test_support::OnDemandAttachments;
    use crate::store::agent_failure_pacing::ConnectionRetryAdmission;
    use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;
    use layer2_core::sandbox::{AgentRuntimeRegistry, AgentRuntimeTarget};

    let (client, name) = database("reconnect_refusal").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let blocked = retained_connection_agent(&fixture, "001_blocked", AgentStatus::Working).await;
    let stalled = retained_connection_agent(&fixture, "001_stalled", AgentStatus::Working).await;
    let unverified =
        retained_connection_agent(&fixture, "002_unverified", AgentStatus::Working).await;
    let ready = retained_connection_agent(&fixture, "003_idle", AgentStatus::Ready).await;
    let (store, owner) = manager(&fixture, "reconnect-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(owner.clone());
    let adapter = Arc::new(ReconnectAdapter {
        missing_status: Some(format!("runtime-{}", unverified.sandbox_id)),
        stalled_runtime: Some(format!("runtime-{}", stalled.sandbox_id)),
        ..Default::default()
    });
    let runtime = format!("runtime-{}", blocked.sandbox_id);
    *adapter.fail_once.lock().unwrap() = Some((
        runtime.clone(),
        layer3_adapter::AdapterError::Rejected("retained tool authority refused".into()),
    ));
    let demand = Arc::new(OnDemandAttachments::new(Arc::new(Notify::new())));
    let mut config = AgentWorkerConfig::new("reconcile-ownership", "reconcile-ownership")
        .with_ownership(Some(owner.clone()))
        .with_lazy_idle_attachments(demand.clone());
    config.retry_delay = Duration::from_secs(60);
    config.open_timeout = Duration::from_millis(200);
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: adapter.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry.clone()),
            registry: registry.clone(),
        },
        config,
    );
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "reconnect-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let target = AgentRuntimeTarget {
        agent_id: ready.id.clone(),
        conversation_id: ready.conversation.conversation_id.clone().unwrap(),
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
    };
    let authority = owner.acquire(&ready.id).await.unwrap().unwrap();
    authority
        .run(registry.recover_missing_attachment(&target))
        .await
        .unwrap();
    assert!(demand.is_requested(&ready.id));
    let mut sweep = ConnectionSweep::default();
    for _ in 0..3 {
        if connections
            .reconcile_slice_in(&scope, SystemTime::now(), &mut sweep)
            .await
            .unwrap()
        {
            break;
        }
    }
    assert!(adapter.fail_once.lock().unwrap().is_none());
    assert_recording(&registry, &ready);
    assert!(records_under(&registry, &ready, &authority.token));
    assert!(!demand.is_requested(&ready.id));
    for agent in [&blocked, &stalled, &unverified] {
        let candidate = AgentConnectionRecoveryCandidate::from_agent(agent).unwrap();
        assert!(matches!(
            store
                .admit_connection_retry(&candidate, SystemTime::now())
                .await
                .unwrap(),
            ConnectionRetryAdmission::PacedUntil(_)
        ));
    }
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    assert_eq!(adapter.streams.lock().unwrap().len(), 1);
    // A new admission invalidates the failed observation without waiting for
    // the retry deadline or replacing the other Agent's existing receiver.
    fixture
        .agents
        .update_one(
            doc! {"_id": blocked.id.as_str()},
            doc! {"$inc": {"agent_command_admission_fence": 1_i64}},
        )
        .await
        .unwrap();
    *adapter.fail_once.lock().unwrap() = Some((
        runtime,
        layer3_adapter::AdapterError::Unavailable("tool store unavailable".into()),
    ));
    assert!(matches!(
        connections.reconcile_in(&scope, SystemTime::now()).await,
        Err(layer2_core::sandbox::store::SandboxStoreError::Unavailable(
            _
        ))
    ));
    assert_eq!(
        connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        1
    );
    assert_recording(&registry, &blocked);
    assert!(records_under(&registry, &ready, &authority.token));
    assert_eq!(adapter.streams.lock().unwrap().len(), 2);
    for agent in [&blocked, &stalled, &unverified, &ready] {
        assert_eq!(
            fixture.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[derive(Default)]
struct PrefixProbe {
    visits: AtomicU64,
    blocked: AtomicBool,
    entered_when_blocked: Notify,
}

impl PrefixProbe {
    async fn observe(&self) {
        self.visits.fetch_add(1, Ordering::Relaxed);
        if self.blocked.load(Ordering::Relaxed) {
            self.entered_when_blocked.notify_one();
            std::future::pending::<()>().await;
        }
    }
}

#[async_trait::async_trait]
impl layer3_adapter::ConversationSettingsSupport for PrefixProbe {
    async fn system_prompt_supported(&self) -> bool {
        false
    }

    async fn managed_context_may_be_ready(&self) -> bool {
        self.observe().await;
        false
    }

    async fn managed_transport_receipt(&self, _: u64) -> Option<String> {
        self.observe().await;
        Some("a".repeat(64))
    }
}

async fn attached_prefix(store: &MongoSandboxStore, suffix: &str) -> Agent {
    let mut agent = retained_connection_agent(store, suffix, AgentStatus::Ready).await;
    let mut settings = agent.settings();
    settings.model = "fixture-model".into();
    agent.conversation.settings = Some(settings);
    agent.revision += 1;
    replace_agent_fixture(store, &agent).await;
    agent
}

async fn paused_rows(store: &MongoSandboxStore, count: usize) {
    let base = retained_connection_agent(store, "100_fill", AgentStatus::Paused).await;
    let rows = (1..count).map(|index| {
        let mut agent = base.clone();
        let suffix = format!("100_fill_{index:03}");
        agent.id = AgentId(format!("agt_agent_work_{suffix}"));
        agent.worktree_id = WorktreeId(format!("wkt_agent_work_{suffix}"));
        agent.creation_key = format!("create-agent-work-{suffix}");
        crate::store::agents::agent_document(&agent).unwrap()
    });
    store.agents.insert_many(rows).await.unwrap();
}

fn sliced_work(budget: Arc<BackgroundBudget>, deadline: Duration) -> BackgroundWork {
    BackgroundWork::new(
        budget,
        "agent_reconciliation_test",
        deadline,
        Duration::ZERO,
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn claimed_command_reattaches_before_unrelated_maintenance_blocks_the_sweep() {
    use crate::sandbox::binding_lifecycle_test_support::OnDemandAttachments;
    use layer2_core::sandbox::{AgentRuntimeRegistry, AgentRuntimeTarget};

    let (client, name) = database("claimed_reattachment").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let blocked = attached_prefix(&fixture, "001_blocked").await;
    let active = retained_connection_agent(&fixture, "900_active", AgentStatus::Working).await;
    let (store, owner) = manager(&fixture, "claimed-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let demand = Arc::new(OnDemandAttachments::new(Arc::new(Notify::new())));
    let (wake, mut commands) = tokio::sync::broadcast::channel(4);
    let worker = configured_worker(
        store.clone(),
        registry.clone(),
        AgentWorkerConfig::new("claimed-owner", "claimed-owner")
            .with_ownership(Some(owner.clone()))
            .with_lazy_idle_attachments(demand.clone())
            .with_command_wake(wake)
            .with_managed_documents(true),
    );
    let probe = Arc::new(PrefixProbe::default());
    probe.blocked.store(true, Ordering::Relaxed);
    let _sender = attach_probes(&registry, &owner, [(&blocked, &probe)]).await;
    let target = AgentRuntimeTarget {
        agent_id: active.id.clone(),
        conversation_id: active.conversation.conversation_id.clone().unwrap(),
        runtime_generation: active.conversation.runtime_generation.unwrap(),
    };
    let authority = owner.acquire(&active.id).await.unwrap().unwrap();
    authority
        .run(registry.recover_missing_attachment(&target))
        .await
        .unwrap();
    assert!(demand.is_requested(&active.id));
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "claimed-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let connections = worker.scoped_connections(store.clone());
    let mut sweep = ConnectionSweep::default();
    {
        let run = connections.reconcile_slice_in(&scope, SystemTime::now(), &mut sweep);
        tokio::pin!(run);
        tokio::select! {
            result = &mut run => panic!("maintenance should still be blocked: {result:?}"),
            () = probe.entered_when_blocked.notified() => {}
        }
        assert!(
            records_under(&registry, &active, &authority.token),
            "the claimed command is still missing its receiver"
        );
        assert_eq!(commands.try_recv().unwrap(), active.id);
        assert!(!demand.is_requested(&active.id));
    }
    // Cancelling the slice must leave the earlier Agent eligible on resume.
    probe.blocked.store(false, Ordering::Relaxed);
    finish_connection_sweep(&worker, store, &scope, SystemTime::now(), &mut sweep, 2).await;
    assert_eq!(probe.visits.load(Ordering::Relaxed), 2);
    assert!(matches!(
        commands.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert_eq!(fixture.get_agent(&active.id).await.unwrap(), Some(active));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_reconciliation_continuation_survives_cancellation_and_wraps() {
    let (client, name) = database("connection_continuation").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (store, owner) = manager(&fixture, "continuation-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let manager = worker(store.clone(), owner.clone(), registry.clone(), true);
    let connections = manager.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "continuation-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let first = attached_prefix(&fixture, "001_first").await;
    let slow = attached_prefix(&fixture, "002_slow").await;
    paused_rows(&fixture, 201).await;
    let tail = retained_connection_agent(&fixture, "900_tail", AgentStatus::Ready).await;
    let first_probe = Arc::new(PrefixProbe::default());
    let slow_probe = Arc::new(PrefixProbe::default());
    slow_probe.blocked.store(true, Ordering::Relaxed);
    let _senders = attach_probes(
        &registry,
        &owner,
        [(&first, &first_probe), (&slow, &slow_probe)],
    )
    .await;
    let now = SystemTime::now();
    let budget = BackgroundBudget::with_concurrency(1);
    let deadline = Duration::from_secs(1);
    for expected in 1..=2 {
        let full = sliced_work(budget.clone(), deadline);
        assert!(full
            .run(|| connections.reconcile_in(&scope, now))
            .await
            .is_err());
        assert_eq!(first_probe.visits.load(Ordering::Relaxed), expected);
        assert_eq!(slow_probe.visits.load(Ordering::Relaxed), expected);
        // The three deliberate timeouts can outlive this manager's membership.
        owner.maintain().await.unwrap();
        assert_eq!(
            fixture.get_agent(&tail.id).await.unwrap().as_ref(),
            Some(&tail)
        );
    }

    let mut sweep = ConnectionSweep::default();
    let first_slice = sliced_work(budget.clone(), deadline);
    assert!(first_slice
        .run_resumable(|| connections.reconcile_slice_in(&scope, now, &mut sweep))
        .await
        .is_err());
    assert_eq!(sweep.visited(), (1, 2));
    assert_eq!(first_probe.visits.load(Ordering::Relaxed), 3);
    let inserted = retained_connection_agent(&fixture, "000_inserted", AgentStatus::Ready).await;
    slow_probe.blocked.store(false, Ordering::Relaxed);
    let foreground = budget.foreground();
    let probe = sliced_work(budget.clone(), deadline);
    assert_eq!(probe.run(|| async { Ok(()) }).await.unwrap(), Some(()));
    drop(foreground);

    let started = std::time::Instant::now();
    let mut slices = 0;
    loop {
        slices += 1;
        assert!(slices <= 8, "bounded pages must reach the tail");
        let previous = sweep.visited();
        let slice = sliced_work(budget.clone(), deadline);
        match slice
            .run_resumable(|| connections.reconcile_slice_in(&scope, now, &mut sweep))
            .await
            .unwrap()
        {
            Some(true) => break,
            Some(false) => {
                let next = sweep.visited();
                assert_eq!(next.0, previous.0 + 1);
                assert!(next.1 > previous.1 && next.1 <= previous.1 + 32);
            }
            None => panic!("the prior slice retained its shared permit"),
        }
    }
    let saved = fixture.get_agent(&tail.id).await.unwrap().unwrap();
    assert_eq!(saved, tail);
    assert_eq!(first_probe.visits.load(Ordering::Relaxed), 3);
    assert_eq!(slow_probe.visits.load(Ordering::Relaxed), 4);
    assert_eq!(
        fixture.get_agent(&inserted.id).await.unwrap().as_ref(),
        Some(&inserted)
    );
    eprintln!("baseline_prefix_visits=2 cancelled_page=1 cancelled_page_rows=2 resumed_pages={slices} candidate_cap=32 tail_ms={} foreground_admissions_between_slices=1", started.elapsed().as_millis());

    assert!(!connections
        .reconcile_slice_in(&scope, now, &mut sweep)
        .await
        .unwrap());
    assert_eq!(
        fixture
            .get_agent(&inserted.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        inserted.revision
    );
    let restart_target =
        retained_connection_agent(&fixture, "000_after_restart", AgentStatus::Ready).await;
    let restarted = worker(store.clone(), owner, registry, true);
    let restarted_connections = restarted.scoped_connections(store);
    assert!(!restarted_connections
        .reconcile_slice_in(&scope, now, &mut ConnectionSweep::default())
        .await
        .unwrap());
    assert_eq!(
        fixture
            .get_agent(&restart_target.id)
            .await
            .unwrap()
            .unwrap()
            .revision,
        restart_target.revision
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_reconciliation_continuation_revisits_prefix_after_repeated_stalls() {
    let (client, name) = database("connection_continuation_stall").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (store, owner) = manager(&fixture, "continuation-stall-owner").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = worker(store.clone(), owner.clone(), registry.clone(), true);
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "continuation-stall-owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let first = attached_prefix(&fixture, "001_first").await;
    let blocked = attached_prefix(&fixture, "002_blocked").await;
    paused_rows(&fixture, 32).await;
    let tail = retained_connection_agent(&fixture, "900_tail", AgentStatus::Ready).await;
    let first_probe = Arc::new(PrefixProbe::default());
    let blocked_probe = Arc::new(PrefixProbe::default());
    blocked_probe.blocked.store(true, Ordering::Relaxed);
    let _senders = attach_probes(
        &registry,
        &owner,
        [(&first, &first_probe), (&blocked, &blocked_probe)],
    )
    .await;
    let budget = BackgroundBudget::with_concurrency(1);
    let mut sweep = ConnectionSweep::default();
    let work = sliced_work(budget.clone(), Duration::from_secs(1));
    let deadline = Err(layer2_core::sandbox::store::SandboxStoreError::Unavailable(
        "agent_reconciliation_test background deadline exceeded".into(),
    ));
    assert_eq!(
        work.run_resumable(|| connections.reconcile_slice_in(
            &scope,
            SystemTime::now(),
            &mut sweep
        ))
        .await,
        deadline
    );
    assert_eq!(first_probe.visits.load(Ordering::Relaxed), 1);
    assert_eq!(blocked_probe.visits.load(Ordering::Relaxed), 1);
    let inserted = retained_connection_agent(&fixture, "000_inserted", AgentStatus::Ready).await;

    // Reconciliation backoff can exceed the member lease. Keep the normal
    // independent maintenance loop alive while the probe blocks each slice.
    let heartbeat = async {
        loop {
            owner.maintain().await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    tokio::pin!(heartbeat);
    for expected in 2..=4 {
        let started = tokio::time::Instant::now();
        let next = work.next_run_at();
        assert!(started < next, "a stalled admission must retain backoff");
        let result = tokio::select! {
            result = work.run_resumable(|| connections.reconcile_slice_in(&scope, SystemTime::now(), &mut sweep)) => result,
            () = &mut heartbeat => unreachable!(),
        };
        let (pages, candidates) = sweep.visited();
        eprintln!(
            "RECONCILIATION_STALL attempt={expected} elapsed_ms={} pages={pages} candidates={candidates} prefix_visits={} blocked_visits={}",
            next.elapsed().as_millis(),
            first_probe.visits.load(Ordering::Relaxed),
            blocked_probe.visits.load(Ordering::Relaxed)
        );
        assert_eq!(result, deadline);
        assert!(tokio::time::Instant::now() >= next);
        assert_eq!(
            first_probe.visits.load(Ordering::Relaxed),
            if expected == 4 { 2 } else { 1 }
        );
        assert_eq!(blocked_probe.visits.load(Ordering::Relaxed), expected);
        assert_eq!(
            fixture.get_agent(&inserted.id).await.unwrap().as_ref(),
            Some(&inserted)
        );
    }

    let saved = fixture.get_agent(&inserted.id).await.unwrap().unwrap();
    assert_eq!(saved, inserted);
    let observed = owner.store.owner(&inserted.id).await.unwrap().unwrap();
    assert_eq!(observed.token.instance_id, scope.member_instance_id);
    assert!(records_under(&registry, &inserted, &observed.token));
    assert_recording(&registry, &inserted);
    assert_eq!(
        fixture.get_agent(&tail.id).await.unwrap().as_ref(),
        Some(&tail)
    );

    blocked_probe.blocked.store(false, Ordering::Relaxed);
    let resume = sliced_work(budget, Duration::from_secs(2));
    assert_eq!(
        resume
            .run_resumable(|| connections.reconcile_slice_in(&scope, SystemTime::now(), &mut sweep))
            .await
            .unwrap(),
        Some(false)
    );
    assert_eq!(
        resume
            .run_resumable(|| connections.reconcile_slice_in(&scope, SystemTime::now(), &mut sweep))
            .await
            .unwrap(),
        Some(true)
    );
    assert_eq!(
        fixture.get_agent(&tail.id).await.unwrap().unwrap().revision,
        tail.revision
    );
    assert_eq!(fixture.get_agent(&inserted.id).await.unwrap(), Some(saved));
    eprintln!("stalled_admissions=2 prefix_recoveries_while_blocked=1 blocker_visits=4 tail_recoveries_after_release=1");
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_reconciliation_continuation_fences_one_tail_recovery_across_managers() {
    let (client, name) = database("connection_continuation_race").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    crate::store::schema::floor_indexes::prepare_test_database(&client.database(&name)).await;
    paused_rows(&fixture, 64).await;
    let mut tail = retained_connection_agent(&fixture, "900_race", AgentStatus::Paused).await;
    let second_client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let second = MongoSandboxStore::open(&second_client, &name)
        .await
        .unwrap();
    let (left_store, left_owner) = manager(&fixture, "left-continuation").await;
    let (right_store, right_owner) = manager(&second, "right-continuation").await;
    let left_registry = Arc::new(LiveAgentRegistry::default());
    let right_registry = Arc::new(LiveAgentRegistry::default());
    let left = worker(
        left_store.clone(),
        left_owner.clone(),
        left_registry.clone(),
        true,
    );
    let right = worker(
        right_store.clone(),
        right_owner,
        right_registry.clone(),
        true,
    );
    let left_connections = left.scoped_connections(left_store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let left_scope = WorkScope {
        member_instance_id: "left-continuation",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let right_connections = right.scoped_connections(right_store.clone());
    let right_scope = WorkScope {
        member_instance_id: "right-continuation",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let (mut left_sweep, mut right_sweep) =
        (ConnectionSweep::default(), ConnectionSweep::default());
    let now = SystemTime::now();
    for _ in 0..2 {
        let (left, right) = tokio::join!(
            left_connections.reconcile_slice_in(&left_scope, now, &mut left_sweep),
            right_connections.reconcile_slice_in(&right_scope, now, &mut right_sweep)
        );
        assert!(!left.unwrap() && !right.unwrap());
    }
    assert_eq!(left_sweep.visited(), (2, 64));
    assert_eq!(right_sweep.visited(), (2, 64));
    tail.status = AgentStatus::Ready;
    tail.revision += 1;
    replace_agent_fixture(&fixture, &tail).await;
    let started = std::time::Instant::now();
    let (left, right) = tokio::join!(
        left_connections.reconcile_slice_in(&left_scope, now, &mut left_sweep),
        right_connections.reconcile_slice_in(&right_scope, now, &mut right_sweep)
    );
    assert!(left.unwrap() && right.unwrap());
    let saved = fixture.get_agent(&tail.id).await.unwrap().unwrap();
    assert_eq!(saved, tail);
    assert_eq!(saved.conversation, tail.conversation);
    let owner = left_owner.store.owner(&tail.id).await.unwrap().unwrap();
    let left_attached = records_under(&left_registry, &tail, &owner.token);
    let right_attached = records_under(&right_registry, &tail, &owner.token);
    assert_ne!(left_attached, right_attached);
    assert_eq!(
        left_attached,
        owner.token.instance_id == left_scope.member_instance_id
    );
    assert_eq!(
        right_attached,
        owner.token.instance_id == right_scope.member_instance_id
    );
    assert_recording(
        if left_attached {
            &left_registry
        } else {
            &right_registry
        },
        &tail,
    );

    eprintln!("replicas=2 pages_per_replica=3 rows_per_replica=65 tail_ms={} fenced_recovery_publications=1", started.elapsed().as_millis());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn agent_reconciliation_continuation_keeps_transport_limit_after_cancellation() {
    let (client, name) = database("connection_transport_continuation").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (store, owner) = manager(&fixture, "continuation-migration").await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let first = attached_prefix(&store, "001_migrate").await;
    const PAUSED_ROWS: usize = 32;
    paused_rows(&store, PAUSED_ROWS).await;
    let second = attached_prefix(&store, "200_migrate").await;
    let third = attached_prefix(&store, "201_migrate").await;
    let probes = [(); 3].map(|_| Arc::new(PrefixProbe::default()));
    probes[0].blocked.store(true, Ordering::Relaxed);
    let worker = configured_worker(
        store.clone(),
        registry.clone(),
        AgentWorkerConfig::new("continuation-migration", "continuation-migration")
            .with_ownership(Some(owner.clone()))
            .with_skip_ineligible_reconciliation(true)
            .with_managed_documents(true)
            .with_access_transport_migration(Some(crate::config::AgentAccessMigration {
                revision: 2,
                origin: "https://new.example".into(),
                agents: [&first, &second, &third]
                    .map(|agent| agent.id.to_string())
                    .to_vec(),
            })),
    );
    let _senders = attach_probes(
        &registry,
        &owner,
        [&first, &second, &third].into_iter().zip(&probes),
    )
    .await;
    let connections = worker.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "continuation-migration",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = SystemTime::now();
    let mut sweep = ConnectionSweep::default();
    {
        let reconciliation = connections.reconcile_slice_in(&scope, now, &mut sweep);
        tokio::pin!(reconciliation);
        tokio::select! {
            outcome = &mut reconciliation => panic!("reconciliation settled before reaching the blocked probe: {outcome:?}"),
            () = probes[0].entered_when_blocked.notified() => {}
        }
        assert!(
            tokio::time::timeout(Duration::from_secs(1), &mut reconciliation)
                .await
                .is_err()
        );
    }
    assert_eq!(probes[0].visits.load(Ordering::Relaxed), 1);
    probes[0].blocked.store(false, Ordering::Relaxed);
    assert!(!connections
        .reconcile_slice_in(&scope, now, &mut sweep)
        .await
        .unwrap());
    finish_connection_sweep(
        &worker,
        store.clone(),
        &scope,
        now,
        &mut sweep,
        PAUSED_ROWS + probes.len(),
    )
    .await;
    assert_eq!(probes[0].visits.load(Ordering::Relaxed), 1);
    assert_eq!(probes[1].visits.load(Ordering::Relaxed), 1);
    assert_eq!(probes[2].visits.load(Ordering::Relaxed), 0);
    assert!(!connections
        .reconcile_slice_in(&scope, now, &mut sweep)
        .await
        .unwrap());
    finish_connection_sweep(
        &worker,
        store.clone(),
        &scope,
        now,
        &mut sweep,
        PAUSED_ROWS + probes.len(),
    )
    .await;
    assert_eq!(probes[2].visits.load(Ordering::Relaxed), 1);
    client.database(&name).drop().await.unwrap();
}

async fn attach_probes<'a>(
    registry: &Arc<LiveAgentRegistry>,
    owner: &Arc<OwnershipCoordinator>,
    probes: impl IntoIterator<Item = (&'a Agent, &'a Arc<PrefixProbe>)>,
) -> Vec<mpsc::Sender<ConversationUpdate>> {
    let mut senders = Vec::new();
    for (agent, probe) in probes {
        let input = ConversationInputSender::spawn(1, |_| async { Ok(()) })
            .with_settings_support(probe.clone());
        senders.push(attach_owned(registry, owner, agent, input).await);
    }
    senders
}

async fn finish_connection_sweep(
    worker: &Arc<AgentWorker>,
    store: Arc<MongoSandboxStore>,
    scope: &WorkScope<'_>,
    now: SystemTime,
    sweep: &mut ConnectionSweep,
    candidates: usize,
) {
    let connections = worker.scoped_connections(store);
    // A slow page may use additional slices. Each incomplete slice must settle a candidate.
    for _ in 0..candidates {
        let (_, previously_visited) = sweep.visited();
        if connections
            .reconcile_slice_in(scope, now, sweep)
            .await
            .unwrap()
        {
            return;
        }
        assert!(sweep.visited().1 > previously_visited);
    }
    panic!("connection sweep must complete within the number of fixture candidates");
}
