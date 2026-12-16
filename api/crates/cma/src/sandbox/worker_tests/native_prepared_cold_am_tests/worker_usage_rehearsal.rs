use super::*;
use crate::sandbox::credential::tests::RoutedCredentialProvider;
use crate::sandbox::provision_pool_v2::ProvisionPoolV2Deps;
use crate::sandbox::worker::fenced_timeout::{constructed, Confirmed, OperationContext};
use crate::sandbox::worker::{SandboxWorker, SandboxWorkerConfig};
use crate::sandbox::worker_tests::{seed_empty_workspace_profile, Harness};
use crate::store::{
    CreateResult, DefaultProfileSpec, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore,
    MongoProfileStore, MongoSandboxStore,
};
use layer2_core::profiles::{content_digest, ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::{
    lifecycle::MajorOpKind,
    store::{
        AgentAdmissionStore, PageRequest, SandboxAdmission, SandboxAdmissionName,
        SandboxAdmissionResult, SandboxAdmissionStore, SandboxEventStore, SandboxStore,
        WorkspaceAdmission, WorkspaceAdmissionKind, WorkspaceAdmissionResult,
        WorkspaceAdmissionStore, WorkspaceStore,
    },
    AgentOrigin, SandboxEventKind, SandboxOrigin, SandboxStatus, WorkspaceOrigin, WorkspaceStatus,
    WorkspaceWorkState,
};
use layer2_core::sandbox_usage::{timestamp, UsageEventKind, UsageTotals};
use layer2_core::sandbox_usage_service::SandboxUsageStore;
use layer2_core::{now_rfc3339, rfc3339_at, sandbox_shard_id, SubjectId};
use std::time::UNIX_EPOCH;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn warm_pool_worker_rehearsal_meters_home_and_ready() {
    run_in_fixture_thread("warm-pool-usage-rehearsal", exercise);
}

async fn exercise() {
    let env = constructed(|| ColdAmEnv::start_with_legacy_pool(false)).await;
    let database = env.client_a.database(&env.db_name);
    migrate_test_db(&database).await;
    let store = Arc::new(
        env.am_a
            .store
            .as_ref()
            .clone()
            .with_allocated_rehearsal_capture()
            .await,
    );
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let context = constructed(|| admit_sandbox_and_children(&env, &store, &harness)).await;
    let id = &context.sandbox_id;
    let initial = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(initial.status, SandboxStatus::Provisioning);
    assert!(initial.runtime.is_none());
    assert!(initial.lifecycle.home.is_none());
    let early = store
        .usage_events(id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    assert_eq!(early.len(), 5);
    assert_eq!(early[0].kind, UsageEventKind::Created);
    assert!(early[1..]
        .iter()
        .all(|event| event.kind == UsageEventKind::Checkpoint
            && event.started_at == event.ended_at
            && event.quantity == UsageTotals::default()));

    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let issuer = RoutedCredentialProvider::with_services(
        custody.clone(),
        &initial.owner,
        initial.credential.reaches.clone(),
    )
    .await;
    let worker = SandboxWorker::new(
        harness.worker_dependencies(
            store.clone(),
            env.am_a.adapter.clone(),
            issuer.controller.clone(),
        ),
        SandboxWorkerConfig::new(
            &context.lease.owner_member,
            "test",
            &env.deployment.image.uri,
            harness.policy.clone(),
        )
        .with_home_policy(Some(home_policy())),
    );
    let pools =
        constructed(|| install_pool(&env, &store, &worker, &context.lease.owner_member)).await;
    let receipt = constructed(|| {
        worker.execute_cold_create_with_runtime_owner_in_fixture_scope(
            &store,
            issuer.controller.as_ref(),
            &custody,
            &context,
            env.am_a.provider_transport.clone(),
        )
    })
    .await
    .unwrap();
    let attached = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(attached.revision, initial.revision + 2);
    let home = attached.lifecycle.home.as_ref().unwrap();
    let origin = home
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    assert_eq!(origin.claim.request.pool.config_sha256, pools);
    assert!(
        home.native_pool.is_none(),
        "worker must retain the detached v2 Home"
    );
    let runtime = attached.runtime.as_ref().unwrap();
    assert_eq!(
        runtime.provision_generation,
        Some(context.runtime_generation)
    );
    let target = MongoWarmPoolV2Store::for_sandbox_store(&store, "test")
        .get_target(&pools)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(target.target.active_claims, 0);

    let published_at = now_rfc3339();
    assert_eq!(
        constructed(|| store.commit_cold_create(&context, &custody, receipt, &published_at))
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let ready = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(ready.status, SandboxStatus::Active);
    assert_eq!(ready.revision, attached.revision + 1);
    assert_eq!(ready.runtime, attached.runtime);
    assert_eq!(ready.lifecycle.home, attached.lifecycle.home);
    let source_events = store.sandbox_events(id, 0, 20).await.unwrap();
    assert_eq!(source_events.len(), 6);
    assert!(matches!(
        source_events[1].kind,
        SandboxEventKind::WorkspaceCreated { .. }
    ));
    assert!(matches!(
        source_events[2].kind,
        SandboxEventKind::WorktreeCreated { .. }
    ));
    assert!(matches!(
        source_events[3].kind,
        SandboxEventKind::AgentCreated { .. }
    ));
    let SandboxEventKind::WorkspaceReady { workspace_id, .. } = &source_events[4].kind else {
        panic!("expected the reserved Workspace to publish Ready");
    };
    assert_eq!(
        store
            .get_workspace(workspace_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorkspaceStatus::Ready
    );
    assert_eq!(
        source_events[5].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        }
    );

    let active = store.usage(id).await.unwrap().unwrap();
    let checkpoint = rfc3339_at(UNIX_EPOCH + Duration::from_secs(active.last_observed_at + 13));
    store
        .checkpoint_usage_one(id.as_str(), &checkpoint)
        .await
        .unwrap();
    let ledger = store
        .usage_events(id, &PageRequest::default())
        .await
        .unwrap()
        .items;

    // The old revision 6 was the first Ready publication. Metering the two
    // previously skipped progress writes moves the old 6, 7 and 8 to 8, 9 and 10.
    let rehearsal = [1, 2, 3, 4, 5, 8, 9, 10];
    assert_eq!(
        ledger.len(),
        10,
        "eight rehearsal observations plus Home and runtime"
    );
    for (index, revision) in rehearsal.into_iter().enumerate() {
        assert_eq!(
            ledger[revision - 1].revision,
            revision as u64,
            "rehearsal revision {}",
            index + 1
        );
    }
    assert_eq!(
        ledger
            .iter()
            .map(|event| event.source_seq)
            .collect::<Vec<_>>(),
        [1, 2, 2, 3, 4, 4, 4, 5, 6, 6]
    );
    assert_eq!(ledger[5].kind, UsageEventKind::ResourcesChanged);
    assert!(!ledger[5].next_allocation.running);
    assert_eq!(
        ledger[5].next_allocation.disk_gib,
        home_policy().capacity_gib
    );
    assert_eq!(ledger[6].kind, UsageEventKind::Started);
    assert!(ledger[6].next_allocation.running);
    assert_eq!(ledger[7].kind, UsageEventKind::StateChanged);
    assert_eq!(ledger[8].kind, UsageEventKind::Checkpoint);
    assert_eq!(ledger[9].kind, UsageEventKind::Checkpoint);
    assert_eq!(ledger[9].ended_at, timestamp(&checkpoint).unwrap());
    assert_eq!(
        ledger[9].quantity,
        UsageTotals {
            uptime_seconds: 13,
            cpu_millis_seconds: 13_000,
            memory_mib_seconds: 13 * 2048,
            disk_gib_seconds: 13 * u64::from(home_policy().capacity_gib),
        }
    );
    let usage = store.usage(id).await.unwrap().unwrap();
    assert_eq!(usage.source_revision, ready.revision);
    assert!(usage.complete_lifecycle);

    store
        .assert_worker_usage_rehearsal(&database, id, &ledger)
        .await;
    env.cleanup().await;
}

async fn admit_sandbox_and_children(
    env: &ColdAmEnv,
    store: &MongoSandboxStore,
    harness: &Harness,
) -> OperationContext {
    let profiles = MongoProfileStore::open(&env.client_a, &env.db_name)
        .await
        .unwrap();
    profiles
        .seed_default_profiles(
            &DefaultProfileSpec {
                cpu_millis: 1000,
                memory_mib: 2048,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8000,
                min_memory_mib: 128,
                max_memory_mib: 16384,
            },
            &[],
        )
        .await
        .unwrap();
    let mut seed = harness.create().await;
    let at = now_rfc3339();
    seed.owner = SubjectId::new("bdb57dd6-13a4-4c49-a18a-dcb0d9322ec0");
    seed.created_at.clone_from(&at);
    seed.updated_at.clone_from(&at);
    seed.last_activity_at.clone_from(&at);
    seed.profile.content.workspace_profiles =
        vec![seed_empty_workspace_profile(&profiles, 0).await];
    seed.profile.digest = content_digest(&seed.profile.content).unwrap();
    let operations = MongoAgentLifecycleStore::open(&env.client_a.database(&env.db_name))
        .await
        .unwrap();
    let CreateResult::Created(operation_id) = operations
        .create(
            &seed.owner,
            "worker-usage-rehearsal",
            LifecycleInput {
                behavior: LifecycleBehavior::PromptRepository,
                managed_agent_instructions: None,
                setup_message: None,
                request: serde_json::from_value(serde_json::json!({"name": "Usage rehearsal"}))
                    .unwrap(),
                resolved_image: None,
                capacity: Some(layer3_adapter::SandboxCapacity {
                    cpu_millis: 1000,
                    memory_mib: 2048,
                }),
                sandbox_availability: Default::default(),
                capabilities: vec![],
                actor: None,
            },
        )
        .await
        .unwrap()
    else {
        panic!("expected a new lifecycle operation");
    };
    seed.origin = SandboxOrigin::Lifecycle {
        operation_id: operation_id.clone(),
    };
    store.install_sandbox_admission_routing_fixture().unwrap();
    let name = SandboxAdmissionName::Allocate(seed.name.clone());
    let SandboxAdmissionResult::Created(parent) = store
        .admit_sandbox(SandboxAdmission::new(seed, name, 1, at.clone()).unwrap())
        .await
        .unwrap()
    else {
        panic!("expected a new Sandbox");
    };
    let context = store
        .read_admitted_sandbox_operation(&parent.id, sandbox_shard_id(parent.id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.lease.op_kind, MajorOpKind::ProvisionSandbox);
    let (_, workspace_id, profile) = store
        .read_cold_create_workspace(&context)
        .await
        .unwrap()
        .unwrap();
    let mut workspace = crate::store::agent_access_fixtures::workspace(&parent, "usage-rehearsal");
    workspace.id = workspace_id;
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    workspace.name = profile.content.name.clone();
    workspace.path = format!("/home/cma/{}", workspace.name);
    workspace.profile = profile;
    workspace.status = WorkspaceStatus::Preparing;
    workspace.created_at.clone_from(&at);
    workspace.ready_at = None;
    workspace.resolved_commit = None;
    workspace.work = WorkspaceWorkState::new(at.clone());
    let WorkspaceAdmissionResult::Created(workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: at.clone(),
        })
        .await
        .unwrap()
    else {
        panic!("expected the Workspace reservation");
    };
    let mut agent = crate::store::agent_access_fixtures::admission(&workspace, "usage-rehearsal");
    agent.origin = AgentOrigin::Lifecycle { operation_id };
    agent.creation_key = format!("lifecycle:{}", content_digest(&agent.origin).unwrap());
    agent.event_at = at;
    agent.profile.digest = content_digest(&agent.profile.content).unwrap();
    store.admit_agent(agent).await.unwrap();
    context
}

async fn install_pool(
    env: &ColdAmEnv,
    store: &MongoSandboxStore,
    worker: &SandboxWorker,
    member: &str,
) -> String {
    let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(store, "test"));
    let client = AgentSandboxClient::new(
        env.am_a.k8s_endpoint.kube_client(),
        k8s_config(),
        CLUSTER_API_AUTHORITY,
    )
    .unwrap();
    let controller = client.warm_pools().clone();
    let plan = controller
        .plan(&NativePoolSpec {
            cold_canary: false,
            generation: 0,
            image: layer3_adapter::released_image(env.deployment.image.uri.clone()),
            cpu_millis: 1000,
            memory_mib: 2048,
            home: home_policy(),
        })
        .unwrap();
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    pools
        .bootstrap_seed_lane_releases(Some(&plan.spec.image.uri), None, now)
        .await
        .unwrap();
    let binding = publish_agent_release(&pools, &controller, &plan, None, now).await;
    let pool_id = binding.config_sha256.clone();
    let adapter = Arc::new(FixturePool {
        controller,
        binding,
        changed: watch::channel(0).0,
        changed_home: false,
    });
    let (_, _, wake) = test_routing(member);
    worker.install_warm_pool_v2(Arc::new(ProvisionPoolV2Deps::new(
        pools, adapter, wake, member, "test",
    )));
    pool_id
}
