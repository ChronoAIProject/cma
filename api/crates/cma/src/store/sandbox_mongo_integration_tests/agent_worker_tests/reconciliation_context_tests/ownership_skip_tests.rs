use super::*;
use layer2_core::agent_ownership::{
    Member, OwnershipCoordinator, OwnershipStore, PROTOCOL_VERSION,
};
use layer3_adapter::ConversationUpdate;
use mongodb::event::cmap::CmapEvent;
use tokio::sync::mpsc;

#[path = "continuation_tests.rs"]
mod continuation;

#[derive(Default)]
struct MaintenanceProbe(AtomicU64);

#[async_trait::async_trait]
impl layer3_adapter::ConversationSettingsSupport for MaintenanceProbe {
    async fn system_prompt_supported(&self) -> bool {
        false
    }

    async fn managed_context_may_be_ready(&self) -> bool {
        assert!(layer2_core::agent_ownership::execution_owner().is_some());
        self.0.fetch_add(1, Ordering::Relaxed);
        true
    }
}

pub(super) async fn manager(
    store: &MongoSandboxStore,
    id: &str,
) -> (Arc<MongoSandboxStore>, Arc<OwnershipCoordinator>) {
    let store = Arc::new(
        store
            .clone()
            .enable_agent_ownership(id.into())
            .await
            .unwrap(),
    );
    let coordinator = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid:8080".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 32,
        },
    )
    .await
    .unwrap();
    (store, coordinator)
}

fn worker(
    store: Arc<MongoSandboxStore>,
    coordinator: Arc<OwnershipCoordinator>,
    registry: Arc<LiveAgentRegistry>,
    skip: bool,
) -> Arc<AgentWorker> {
    configured_worker(
        store,
        registry,
        AgentWorkerConfig::new("reconcile-ownership", "reconcile-ownership")
            .with_ownership(Some(coordinator))
            .with_skip_ineligible_reconciliation(skip)
            .with_managed_documents(true),
    )
}

fn configured_worker(
    store: Arc<MongoSandboxStore>,
    registry: Arc<LiveAgentRegistry>,
    config: AgentWorkerConfig,
) -> Arc<AgentWorker> {
    AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: Arc::new(ReconnectAdapter::default()),
            skills: Arc::new(EmptyAgentSkillResolver),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store, registry.clone()),
            registry,
        },
        config,
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn foreign_ownership_deferral_saves_checkouts_and_rechecks_after_handoff() {
    let (_, name) = database("reconcile_foreign_owner").await;
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let checkouts = Arc::new(AtomicU64::new(0));
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let observed = checkouts.clone();
    options.cmap_event_handler = Some(EventHandler::callback(move |event| {
        if matches!(event, CmapEvent::ConnectionCheckedOut(_)) {
            observed.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let client = Client::with_options(options).unwrap();
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut agent = retained_connection_agent(&fixture, "foreign", AgentStatus::Paused).await;
    let (left_store, left) = manager(&fixture, "left").await;
    let owner = left.acquire(&agent.id).await.unwrap().unwrap();
    let mut buckets = vec![layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    for index in 0..7 {
        let name = format!("foreign_peer_{index}");
        let peer = retained_connection_agent(&fixture, &name, AgentStatus::Paused).await;
        left.acquire(&peer.id).await.unwrap().unwrap();
        buckets.push(layer2_core::sandbox_shard_id(peer.sandbox_id.as_str()));
    }
    buckets.sort_unstable();
    buckets.dedup();
    let scope = |member_instance_id| WorkScope {
        member_instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let build = |store: Arc<MongoSandboxStore>, coordinator: Arc<OwnershipCoordinator>, enabled| {
        let registry = Arc::new(LiveAgentRegistry::default());
        let worker = configured_worker(
            store,
            registry.clone(),
            AgentWorkerConfig::new("reconcile-foreign-owner", "reconcile-foreign-owner")
                .with_ownership(Some(coordinator))
                .with_defer_foreign_reconciliation(enabled),
        );
        (worker, registry)
    };
    let (left_baseline, _) = build(left_store.clone(), left.clone(), false);
    let (left_enabled, left_registry) = build(left_store.clone(), left.clone(), true);
    let measure =
        |worker: Arc<AgentWorker>, store: Arc<MongoSandboxStore>, member: &'static str| {
            let checkouts = checkouts.clone();
            let scope = scope(member);
            async move {
                let connections = worker.scoped_connections(store);
                let before = checkouts.load(Ordering::Relaxed);
                assert_eq!(
                    connections
                        .reconcile_in(&scope, SystemTime::now())
                        .await
                        .unwrap(),
                    0
                );
                checkouts.load(Ordering::Relaxed) - before
            }
        };
    let single_baseline = measure(left_baseline.clone(), left_store.clone(), "left").await;
    let single_enabled = measure(left_enabled.clone(), left_store.clone(), "left").await;
    assert_eq!(single_enabled, single_baseline);

    let (right_store, right) = manager(&fixture, "right").await;
    let (right_baseline, _) = build(right_store.clone(), right.clone(), false);
    let (right_enabled, right_registry) = build(right_store.clone(), right.clone(), true);
    let paired_baseline = measure(left_baseline, left_store.clone(), "left").await
        + measure(right_baseline, right_store.clone(), "right").await;
    let paired_enabled = measure(left_enabled, left_store.clone(), "left").await
        + measure(right_enabled.clone(), right_store.clone(), "right").await;
    assert_eq!(paired_enabled, single_enabled + 2);
    assert!(paired_baseline >= paired_enabled + 3);
    println!("reconciliation checkout count N=1 {single_baseline}->{single_enabled} N=2 {paired_baseline}->{paired_enabled}");
    assert_eq!(
        right.store.owner(&agent.id).await.unwrap().unwrap().token,
        owner.token
    );
    assert_eq!(
        fixture.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );

    agent.status = AgentStatus::Ready;
    agent.revision += 1;
    replace_agent_fixture(&fixture, &agent).await;
    assert_eq!(
        measure(right_enabled.clone(), right_store.clone(), "right").await,
        2
    );
    assert_eq!(
        fixture.get_agent(&agent.id).await.unwrap().as_ref(),
        Some(&agent)
    );

    let predecessor = left_store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .unwrap();
    let log = fixture.agent_log(&agent.id, 0, 10).await.unwrap();
    assert!(!records_under(&right_registry, &agent, &owner.token));

    left.begin_drain().await;
    left.handoff(&owner, async { Ok(()) }).await.unwrap();
    let right_connections = right_enabled.scoped_connections(right_store.clone());
    let right_scope = scope("right");
    let now = SystemTime::now();
    assert_eq!(
        right_connections
            .reconcile_in(&right_scope, now)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        right_connections
            .reconcile_in(&right_scope, now)
            .await
            .unwrap(),
        0
    );
    let successor = right.store.owner(&agent.id).await.unwrap().unwrap();
    assert_eq!(successor.token.instance_id, "right");
    assert!(successor.token.epoch > owner.token.epoch);
    assert!(records_under(&right_registry, &agent, &successor.token));
    assert!(!records_under(&right_registry, &agent, &owner.token));
    assert!(!records_under(&left_registry, &agent, &successor.token));
    let current = right_store
        .read_runtime_attachment(&successor.token, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.attachment, predecessor.attachment);
    assert_eq!(current.agent, agent);
    assert!(left_store
        .read_runtime_attachment(&owner.token, None)
        .await
        .unwrap()
        .is_none());
    assert_eq!(fixture.agent_log(&agent.id, 0, 10).await.unwrap(), log);
    client.database(&name).drop().await.unwrap();
}

fn attach(
    registry: &Arc<LiveAgentRegistry>,
    agent: &Agent,
    generation_offset: u64,
    published: bool,
    input: ConversationInputSender,
) -> mpsc::Sender<ConversationUpdate> {
    let (sender, receiver) = mpsc::channel(1);
    let attachment = registry
        .attach(
            agent.id.clone(),
            agent.conversation.conversation_id.clone().unwrap(),
            agent.conversation.runtime_generation.unwrap() + generation_offset,
            agent.operation_fence(),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            input,
            receiver,
            Arc::new(IdleRecorder),
        )
        .unwrap();
    if published {
        registry.publish_and_activate(&attachment).unwrap();
    }
    sender
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ownership_skip_uses_exact_staged_and_published_targets_and_keeps_default() {
    let (client, name) = database("ownership_skip").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (store, authority) = manager(&fixture, "owner").await;
    let ownership = store.agent_ownership.as_ref().unwrap();
    let registry = Arc::new(LiveAgentRegistry::default());
    let staged = retained_connection_agent(&fixture, "staged", AgentStatus::Paused).await;
    let published = retained_connection_agent(&fixture, "published", AgentStatus::Paused).await;
    let detached = retained_connection_agent(&fixture, "detached", AgentStatus::Paused).await;
    let stale = retained_connection_agent(&fixture, "mismatched", AgentStatus::Paused).await;
    let mut maintained =
        retained_connection_agent(&fixture, "maintained", AgentStatus::Ready).await;
    let mut settings = maintained.settings();
    settings.model = "fixture-model".into();
    maintained.conversation.settings = Some(settings);
    maintained.revision += 1;
    replace_agent_fixture(&fixture, &maintained).await;
    let input = || ConversationInputSender::spawn(1, |_| async { Ok(()) });
    let maintenance = Arc::new(MaintenanceProbe::default());
    let _senders = [
        attach(&registry, &staged, 0, false, input()),
        attach(&registry, &published, 0, true, input()),
        attach(&registry, &stale, 1, true, input()),
        attach(
            &registry,
            &maintained,
            0,
            true,
            input().with_settings_support(maintenance.clone()),
        ),
    ];
    let enabled = worker(store.clone(), authority.clone(), registry.clone(), true);
    let enabled_connections = enabled.scoped_connections(store.clone());
    let buckets: Vec<_> = (0..layer2_core::SHARD_BUCKET_COUNT).collect();
    let scope = WorkScope {
        member_instance_id: "owner",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    assert_eq!(
        enabled_connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    assert_eq!(maintenance.0.load(Ordering::Relaxed), 1);
    for agent in [&staged, &published] {
        assert!(ownership.has_owner_history(&agent.id).await.unwrap());
    }
    for agent in [&detached, &stale] {
        assert!(!ownership.has_owner_history(&agent.id).await.unwrap());
    }

    let disabled = worker(store.clone(), authority, registry, false);
    let disabled_connections = disabled.scoped_connections(store.clone());
    assert_eq!(
        disabled_connections
            .reconcile_in(&scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    for agent in [&detached, &stale] {
        assert!(ownership.has_owner_history(&agent.id).await.unwrap());
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ownership_skip_reloads_an_agent_changed_without_a_wake_and_fences_one_recovery() {
    let (client, name) = database("ownership_recovery").await;
    let fixture = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut agent = retained_connection_agent(&fixture, "missed_wake", AgentStatus::Paused).await;
    let (left_store, left_manager) = manager(&fixture, "left").await;
    let (right_store, right_manager) = manager(&fixture, "right").await;
    let left_registry = Arc::new(LiveAgentRegistry::default());
    let right_registry = Arc::new(LiveAgentRegistry::default());
    let left = worker(
        left_store.clone(),
        left_manager,
        left_registry.clone(),
        true,
    );
    let right = worker(
        right_store.clone(),
        right_manager,
        right_registry.clone(),
        true,
    );
    let ownership = left_store.agent_ownership.as_ref().unwrap();
    let left_connections = left.scoped_connections(left_store.clone());
    let right_connections = right.scoped_connections(right_store);
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let left_scope = WorkScope {
        member_instance_id: "left",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let right_scope = WorkScope {
        member_instance_id: "right",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    assert_eq!(
        left_connections
            .reconcile_in(&left_scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        right_connections
            .reconcile_in(&right_scope, SystemTime::now())
            .await
            .unwrap(),
        0
    );
    assert!(!ownership.has_owner_history(&agent.id).await.unwrap());

    // A write from another process cannot deliver this process's local wake.
    agent.status = AgentStatus::Ready;
    agent.revision += 1;
    replace_agent_fixture(&fixture, &agent).await;
    let now = SystemTime::now();
    let (first, second) = tokio::join!(
        left_connections.reconcile_in(&left_scope, now),
        right_connections.reconcile_in(&right_scope, now)
    );
    assert_eq!(first.unwrap() + second.unwrap(), 1);
    let saved = fixture.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(saved, agent);
    assert_eq!(saved.conversation, agent.conversation);
    let owner = ownership.owner(&agent.id).await.unwrap().unwrap();
    let left_attached = records_under(&left_registry, &agent, &owner.token);
    let right_attached = records_under(&right_registry, &agent, &owner.token);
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
        &agent,
    );
    let (again_left, again_right) = tokio::join!(
        left_connections.reconcile_in(&left_scope, now),
        right_connections.reconcile_in(&right_scope, now)
    );
    assert_eq!(again_left.unwrap() + again_right.unwrap(), 0);
    assert_eq!(fixture.get_agent(&agent.id).await.unwrap(), Some(saved));
    client.database(&name).drop().await.unwrap();
}
