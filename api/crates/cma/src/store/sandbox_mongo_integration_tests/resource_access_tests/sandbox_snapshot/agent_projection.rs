use super::{access_measurement_trace as meter, batch_fixture::*, *};
use layer2_core::sandbox::HierarchyReadError;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn runtime_policy_refreshes_two_manager_cells_and_resumes_after_worker_faults() {
    use crate::{
        runtime_policy::Refresh,
        shutdown::ShutdownCoordinator,
        store::runtime_switches::{schema, MongoRuntimeSwitchStore, SeedPlan},
        worker_supervision::{panic_next_poll, Workers},
    };
    use cma_runtime_policy::{
        Freshness, RegistryV1, RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell,
    };
    use layer2_core::runtime_switches::{
        ChangeCommand, ChangeId, ReasonCode, RuntimeSwitchService,
    };
    use std::time::{Duration, Instant};
    use uuid::Uuid;

    let (client, name) = database("runtime_switch_refresh").await;
    let db = client.database(&name);
    let config =
        crate::config::configured_fixture(&[("CHRONO_RUNTIME_SWITCH_SOURCE", "platform")]).unwrap();
    let primary = config.runtime_policy();
    let peer = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    assert!(Arc::ptr_eq(&primary, &config.clone().runtime_policy()));
    assert!(Refresh::compose(db.clone(), primary.clone(), false)
        .await
        .is_err());
    while schema::apply_next(&db).await.unwrap() {}
    let (_, primary_refresh) = Refresh::compose(db.clone(), primary.clone(), false)
        .await
        .unwrap();
    let (_, peer_refresh) = Refresh::compose(db.clone(), peer.clone(), false)
        .await
        .unwrap();
    let mut primary_shutdown = ShutdownCoordinator::new();
    let mut peer_shutdown = ShutdownCoordinator::new();
    let peer_workers = Workers::new();
    primary_refresh
        .unwrap()
        .spawn(&mut primary_shutdown, &Workers::new());
    peer_refresh
        .unwrap()
        .spawn(&mut peer_shutdown, &peer_workers);
    assert_eq!(
        peer.for_operation(Instant::now()).freshness(),
        Freshness::ColdFallback
    );

    let store = Arc::new(MongoRuntimeSwitchStore::connect(db.clone()).await.unwrap());
    let operator = Caller::new(
        SubjectId::new("switch-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let epoch = Uuid::new_v4();
    let seed = SeedPlan::dry_run(&[RegistryV1::defaults(Scope::AgentManager)])
        .unwrap()
        .initialize(
            &store,
            ChangeId {
                epoch,
                operation_id: Uuid::new_v4(),
            },
            operator.subject.clone(),
        )
        .await
        .unwrap();
    let service = RuntimeSwitchService::new(store, primary.clone()).with_writes_enabled(true);
    let key = RuntimeSwitchKey::GatewayContextDiagnostics;
    let changed = service
        .change(
            &operator,
            ChangeCommand {
                expected_epoch: epoch,
                expected_revision: seed.version.revision,
                operation_id: Uuid::new_v4(),
                set: [(key, true)].into_iter().collect(),
                reset_keys: Vec::new(),
                reason_code: ReasonCode::Configure,
                issue_number: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        primary.for_operation(Instant::now()).enabled(key),
        Some(true)
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let policy = peer.for_operation(Instant::now());
            if policy.version() == Some(&changed.version) {
                assert_eq!(policy.enabled(key), Some(true));
                assert_eq!(policy.freshness(), Freshness::Fresh);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    for cell in [&primary, &peer] {
        let projection = cell.event_gateway_projection(Instant::now()).unwrap();
        assert_eq!(projection.version, changed.version);
    }
    assert_eq!(primary_shutdown.drain().await, 0);
    let checkpoint = db.collection::<Document>(schema::CHECKPOINTS);
    let checkpoint_id = doc! { "_id": epoch.to_string() };
    let checkpoint_revision = || async {
        checkpoint
            .find_one(checkpoint_id.clone())
            .await
            .unwrap()
            .and_then(|row| row.get_i64("revision").ok())
    };
    tokio::time::timeout(Duration::from_secs(8), async {
        while checkpoint_revision().await != Some(changed.version.revision.get()) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the first Activity checkpoint must be durable");

    let refresh = peer_workers.get("runtime_switch_refresh");
    let projector = peer_workers.get("runtime_switch_activity");
    panic_next_poll(&refresh);
    panic_next_poll(&projector);
    let wait_for_refresh = async {
        while refresh.snapshot().state != "backoff" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let held = peer.for_operation(Instant::now());
        assert_eq!(held.freshness(), Freshness::Stale);
        assert_eq!(held.version(), Some(&changed.version));
        assert_eq!(held.enabled(key), Some(true));
    };
    let wait_for_projector = async {
        while projector.snapshot().state != "backoff" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(wait_for_refresh, wait_for_projector);
    })
    .await
    .expect("both supervisors must observe the faults");

    let recovered = service
        .change(
            &operator,
            ChangeCommand {
                expected_epoch: epoch,
                expected_revision: changed.version.revision,
                operation_id: Uuid::new_v4(),
                set: [(key, false)].into_iter().collect(),
                reset_keys: Vec::new(),
                reason_code: ReasonCode::Configure,
                issue_number: None,
            },
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let policy = peer.for_operation(Instant::now());
            if policy.version() == Some(&recovered.version)
                && checkpoint_revision().await == Some(recovered.version.revision.get())
            {
                assert_eq!(policy.freshness(), Freshness::Fresh);
                assert_eq!(policy.enabled(key), Some(false));
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("both workers must recover on the original snapshot cell");
    assert_eq!(peer_shutdown.drain().await, 0);
    assert_eq!(refresh.snapshot().state, "stopped");
    assert_eq!(projector.snapshot().state, "stopped");
    db.drop().await.unwrap();
    client.shutdown().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn projected_agents_keep_detail_parity_without_unused_payload_bytes() {
    let (admin, name) = database("sandbox_agent_projection_bytes").await;
    let trace = Arc::new(meter::Meter::default());
    let client = meter::client(&trace).await;
    let (store, target) = fixture(&client, &name).await;
    let template = template(&store, &target).await;
    let root = seed(&store, &template, "projected", 4, 4).await;
    let caller = Caller {
        subject: root.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let expected = service(store.clone())
        .sandbox(&caller, &root.id)
        .await
        .unwrap();
    // A retained optional payload increases full BSON size without changing the
    // decoded Agent. Projection size must be independent of that payload.
    let mut unpadded_bytes = [0; 3];
    for padded in [false, true] {
        if padded {
            store
                .agents
                .update_many(
                    doc! {"sandbox_id": root.id.as_str()},
                    doc! {"$set": {"retained_padding": "x".repeat(256 * 1024)}},
                )
                .await
                .unwrap();
        }
        for hierarchy_mode in 0..3 {
            let mut bytes = [0; 2];
            for projected in [false, true] {
                trace.clear();
                let reader =
                    service(mode(&store, hierarchy_mode).with_sandbox_agent_projection(projected));
                assert_eq!(reader.sandbox(&caller, &root.id).await.unwrap(), expected);
                let stats = trace.stats.lock().unwrap().clone();
                assert_eq!(stats.agent_docs, 16);
                assert!(stats.commands.keys().all(|key| !key.contains("agent_log")));
                bytes[usize::from(projected)] = stats.agent_bytes;
                assert_eq!(stats.count(), [11, 10, 8][hierarchy_mode]);
                println!("PROJECTION_BYTES mode={hierarchy_mode} projected={projected} padded={padded} agents={} bytes={} commands={}", stats.agent_docs, stats.agent_bytes, stats.count());
            }
            if padded {
                assert_eq!(bytes[1], unpadded_bytes[hierarchy_mode]);
            } else {
                unpadded_bytes[hierarchy_mode] = bytes[1];
            }
            assert!(bytes[1] < bytes[0]);
            assert!(
                bytes[1] < 16 * 1024,
                "lineage payload stays bounded independently of padding"
            );
        }
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn projection_omits_conversation_checks_only_for_sandbox_details() {
    let (client, name) = database("sandbox_projection_validation_boundary").await;
    let (store, target) = fixture(&client, &name).await;
    let record = template(&store, &target).await;
    let caller = Caller {
        subject: record.sandbox.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let expected = service(store.clone())
        .sandbox(&caller, &record.sandbox.id)
        .await
        .unwrap();
    store
        .agents
        .update_one(
            doc! {},
            doc! {"$set": {"record.conversation.active_turn":1}},
        )
        .await
        .unwrap();
    use cma_runtime_policy::{RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell};
    for hierarchy_mode in 0..3 {
        let policy = Arc::new(SnapshotCell::platform(Scope::AgentManager));
        let epoch = uuid::Uuid::new_v4();
        let configured = mode(&store, hierarchy_mode).with_runtime_policy(policy.clone());
        let reader = service(configured.clone());
        for (revision, projected) in [(1, false), (2, true), (3, false)] {
            crate::runtime_policy::install_test_policy(
                &policy,
                epoch,
                revision,
                [(RuntimeSwitchKey::SandboxAgentProjection, projected)],
            );
            let observed = policy.for_operation(std::time::Instant::now());
            let detail = reader
                .with_detail_policy(&observed)
                .sandbox(&caller, &record.sandbox.id)
                .await;
            if projected {
                assert_eq!(detail.unwrap(), expected);
            } else {
                assert!(matches!(detail, Err(HierarchyReadError::Corrupt(_))));
            }
            assert!(matches!(
                reader.workspace(&caller, &record.workspaces[0].id).await,
                Err(HierarchyReadError::Corrupt(_))
            ));
            assert_eq!(
                configured.resource_access_snapshot(&target).await,
                Err(ResourceAccessStoreError::Corrupt)
            );
            // Lifecycle and retirement callers keep the complete aggregate port.
            let full = configured
                .read_sandbox_hierarchy(&record.sandbox.id)
                .await
                .unwrap()
                .unwrap();
            assert!(full.agents[0].validate_conversation().is_err());
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn projection_preserves_all_lineage_corruption_refusals() {
    let (client, name) = database("sandbox_projection_corruption").await;
    let (store, target) = fixture(&client, &name).await;
    let record = template(&store, &target).await;
    let caller = Caller {
        subject: record.sandbox.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let original = store.agents.find_one(doc! {}).await.unwrap().unwrap();
    for change in [
        doc! {"owner": "incorrect-query-owner"},
        doc! {"workspace_id": "incorrect-query-workspace"},
        doc! {"worktree_id": "incorrect-query-worktree"},
        doc! {"record.id": "incorrect-aggregate-id"},
        doc! {"revision": 9},
        doc! {"revision": 0, "record.revision": 0},
        doc! {"owner": "foreign-owner", "record.owner": "foreign-owner"},
        doc! {"worktree_id": "missing-worktree", "record.worktree_id": "missing-worktree"},
        doc! {"workspace_id": "missing-workspace", "record.workspace_id": "missing-workspace"},
        doc! {"document_schema_version": 999},
        doc! {"record.revision": "invalid-type"},
    ] {
        store
            .agents
            .update_one(doc! {}, doc! {"$set": change})
            .await
            .unwrap();
        for hierarchy_mode in 0..3 {
            for projected in [false, true] {
                let reader =
                    service(mode(&store, hierarchy_mode).with_sandbox_agent_projection(projected));
                assert!(matches!(
                    reader.sandbox(&caller, &record.sandbox.id).await,
                    Err(HierarchyReadError::Corrupt(_))
                ));
            }
        }
        store
            .agents
            .replace_one(doc! {}, original.clone())
            .await
            .unwrap();
    }
    store.agents.delete_one(doc! {}).await.unwrap();
    for hierarchy_mode in 0..3 {
        for projected in [false, true] {
            let reader =
                service(mode(&store, hierarchy_mode).with_sandbox_agent_projection(projected));
            assert!(matches!(
                reader.sandbox(&caller, &record.sandbox.id).await,
                Err(HierarchyReadError::Corrupt(_))
            ));
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn projected_detail_keeps_empty_hierarchies_and_concealment() {
    let (client, name) = database("sandbox_projection_empty").await;
    let (store, target) = fixture(&client, &name).await;
    let template = template(&store, &target).await;
    let caller = Caller {
        subject: template.sandbox.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let foreign = Caller {
        subject: SubjectId::new("foreign-fixture"),
        authorization: caller.authorization.clone(),
    };
    for (label, workspaces, agents) in [("empty", 0, 0), ("workspaces", 4, 0), ("one", 1, 1)] {
        let root = seed(&store, &template, label, workspaces, agents).await;
        let expected = service(store.clone())
            .sandbox(&caller, &root.id)
            .await
            .unwrap();
        for hierarchy_mode in 0..3 {
            for projected in [false, true] {
                let reader =
                    service(mode(&store, hierarchy_mode).with_sandbox_agent_projection(projected));
                assert_eq!(reader.sandbox(&caller, &root.id).await.unwrap(), expected);
                assert_eq!(
                    reader.sandbox(&foreign, &root.id).await,
                    Err(HierarchyReadError::NotFound)
                );
                assert_eq!(
                    reader
                        .sandbox(&caller, &SandboxId("sbx_absent".into()))
                        .await,
                    Err(HierarchyReadError::NotFound)
                );
            }
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[path = "runtime_policy_propagation.rs"]
mod propagation;
