use super::*;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};

#[path = "resize_tests/planner.rs"]
mod planner;
#[path = "resize_tests/targets.rs"]
mod targets;
pub(in crate::warm_pools) use planner::PoolBackend;
pub(super) use planner::{Planner, RetirementCall};
pub(super) use targets::Targets;

pub(super) fn service(
    original: PoolTarget,
    current: NativePoolConfiguration,
) -> (Arc<NativeWarmPools>, Arc<Memory>) {
    let calls = Arc::new(Mutex::new(vec![]));
    let store = Arc::new(Memory {
        target: Mutex::new(original),
        bind_response_loss: AtomicBool::new(false),
        retirement_block: Mutex::new(std::collections::VecDeque::new()),
        drain_block: Mutex::new(std::collections::VecDeque::new()),
        calls: calls.clone(),
    });
    let adapter = CodexAdapter::with_backend(
        PoolBackend(Provider {
            calls,
            original: current.clone(),
            refuse_replaced_uid: AtomicBool::new(false),
            retired: AtomicBool::new(false),
        }),
        CodexSandboxSpec::default(),
    );
    let service = NativeWarmPools::new(
        store.clone(),
        Arc::new(adapter),
        current.spec.image.uri,
        Some(current.spec.home),
        layer3_adapter::SandboxCapacity {
            cpu_millis: 2000,
            memory_mib: 8192,
        },
        1,
        None,
    );
    (service, store)
}

fn operator() -> Caller {
    Caller::new(
        layer2_core::SubjectId("operator".into()),
        layer2_core::Authorization::new([Capability::ConfigurePlatform]),
    )
}

fn original_target() -> PoolTarget {
    let mut original = target();
    original.plan.spec.image = deployment_image(original.plan.spec.image.uri);
    original
}

#[tokio::test]
async fn stale_nonzero_resize_never_reaches_the_store() {
    let original = original_target();
    let mut next_image = original.plan.clone();
    next_image.spec.image.uri = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let mut next_policy = original.plan.clone();
    next_policy.pod_policy.service_account = "current-service".into();
    let mut next_home = original.plan.clone();
    next_home.spec.home.capacity_gib += 1;
    for current in [next_image, next_policy, next_home] {
        let (service, store) = service(original.clone(), current);
        let result = service
            .resize(
                &operator(),
                &original.id,
                ResizeWarmPoolBody {
                    expected_revision: original.revision as u64,
                    target_replicas: 4,
                },
            )
            .await;
        assert!(matches!(result, Err(WarmPoolError::Conflict)));
        assert!(store.calls.lock().unwrap().is_empty());
        let retained = store.target.lock().unwrap();
        assert_eq!(retained.revision, original.revision);
        assert_eq!(retained.target_replicas, original.target_replicas);
        assert_eq!(retained.plan, original.plan);
    }
}

#[tokio::test]
async fn stale_zero_resize_keeps_original_authority_and_reaches_the_store_once() {
    let original = original_target();
    let mut current = original.plan.clone();
    current.spec.image.uri = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (service, store) = service(original.clone(), current);
    let result = service
        .resize(
            &operator(),
            &original.id,
            ResizeWarmPoolBody {
                expected_revision: original.revision as u64,
                target_replicas: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(result.target_replicas, 0);
    assert_eq!(result.image, original.plan.spec.image.uri);
    assert_eq!(*store.calls.lock().unwrap(), ["store-resize:wp_test:1:0"]);
    let retained = store.target.lock().unwrap();
    assert_eq!(retained.plan, original.plan);
    assert_eq!(retained.binding, original.binding);
    assert_eq!(retained.revision, original.revision + 1);
}

#[tokio::test]
async fn current_pools_with_nondefault_resources_can_be_resized() {
    for (cpu, memory) in [(1000, 1024), (4000, 16384)] {
        let mut original = original_target();
        original.plan.spec.cpu_millis = cpu;
        original.plan.spec.memory_mib = memory;
        original.requested.cpu_millis = cpu;
        original.requested.memory_mib = memory;
        let (service, store) = service(original.clone(), original.plan.clone());
        assert_ne!(cpu, service.default_capacity.cpu_millis);
        assert_ne!(memory, service.default_capacity.memory_mib);
        let result = service
            .resize(
                &operator(),
                &original.id,
                ResizeWarmPoolBody {
                    expected_revision: original.revision as u64,
                    target_replicas: 5,
                },
            )
            .await
            .unwrap();
        assert_eq!((result.cpu_millis, result.memory_mib), (cpu, memory));
        assert_eq!(result.target_replicas, 5);
        assert_eq!(*store.calls.lock().unwrap(), ["store-resize:wp_test:1:5"]);
        assert_eq!(store.target.lock().unwrap().plan, original.plan);
    }
}

#[tokio::test]
async fn machine_pool_survives_reconciliation_beside_a_different_agent_image() {
    let mut original = original_target();
    original.machine = true;
    original.document_schema_version = 2;
    let (mut service, store) = service(original.clone(), original.plan.clone());
    let service_mut = Arc::get_mut(&mut service).unwrap();
    let agent = service_mut.released_images().agent.uri;
    service_mut.set_released(
        format!("registry.example/agent@sha256:{}", "b".repeat(64)),
        Some((agent, 2)),
    );
    assert!(!service_mut.current_plan(&original).unwrap());
    service_mut.default_capacity = layer3_adapter::SandboxCapacity {
        cpu_millis: original.plan.spec.cpu_millis,
        memory_mib: original.plan.spec.memory_mib,
    };
    assert!(service.current_plan(&original).unwrap());
    service
        .resize(
            &operator(),
            &original.id,
            ResizeWarmPoolBody {
                expected_revision: 1,
                target_replicas: 2,
            },
        )
        .await
        .unwrap();
    // A current machine plan's resize is the operator's carried decision.
    assert_eq!(
        *store.calls.lock().unwrap(),
        ["store-resize:wp_test:1:2:choice"]
    );
    let mut wrong_channel = original.clone();
    wrong_channel.machine = false;
    assert!(!service.current_plan(&wrong_channel).unwrap());
    let service_mut = Arc::get_mut(&mut service).unwrap();
    let agent = service_mut.released_images().agent.uri;
    service_mut.set_released(agent, None);
    assert!(!service.current_plan(&original).unwrap());
}

#[tokio::test]
async fn warm_pool_list_names_the_machine_pool_and_its_configured_image() {
    let mut original = original_target();
    original.machine = true;
    original.document_schema_version = 2;
    let (mut service, _) = service(original.clone(), original.plan.clone());
    let service_mut = Arc::get_mut(&mut service).unwrap();
    let agent = service_mut.released_images().agent.uri;
    service_mut.set_released(
        format!("registry.example/agent@sha256:{}", "b".repeat(64)),
        Some((agent, 2)),
    );
    // Which pool is the desktop pool is durable target data, not inventory;
    // without a home policy the list skips both inventory and default planning.
    service_mut.home = None;
    let list = service.list(&operator()).await.unwrap();
    assert!(!list.available);
    assert!(list.items[0].machine);
    assert_eq!(list.items[0].image, original.plan.spec.image.uri);
    assert_eq!(
        list.machine_image.as_deref(),
        Some(original.plan.spec.image.uri.as_str())
    );
    assert_ne!(list.default_image, original.plan.spec.image.uri);
    let service_mut = Arc::get_mut(&mut service).unwrap();
    let agent = service_mut.released_images().agent.uri;
    service_mut.set_released(agent, None);
    let list = service.list(&operator()).await.unwrap();
    assert!(list.items[0].machine);
    assert_eq!(list.machine_image, None);
}

#[tokio::test]
async fn target_fencing_defaults_off_and_preserves_legacy_provider_calls() {
    let original = original_target();
    let (worker, store) = service(original.clone(), original.plan.clone());
    assert!(!worker.target_fencing);
    worker.reconcile_one().await.unwrap();
    let calls = store.calls.lock().unwrap();
    assert!(calls.iter().any(|call| call == "resize:3"));
    assert!(calls.iter().any(|call| call == "finish:true"));
}

#[tokio::test]
async fn enabled_target_fencing_never_falls_back_to_an_unversioned_provider() {
    let original = original_target();
    let (worker, store) = service(original.clone(), original.plan.clone());
    let worker = worker.with_target_fencing(true);
    worker.reconcile_one().await.unwrap();
    let calls = store.calls.lock().unwrap();
    assert!(!calls.iter().any(|call| call.starts_with("resize:")));
    assert!(calls.iter().any(|call| call == "finish:false"));
    assert!(store.target.lock().unwrap().error.is_some());
}

pub(super) fn pinned(name: &str, digit: char) -> String {
    format!(
        "registry.example/{name}@sha256:{}",
        digit.to_string().repeat(64)
    )
}

/// One Agent Manager pod: its own planner, deployment images and env targets.
pub(super) fn deployment(
    store: Arc<dyn PoolTargetStore>,
    planner: Planner,
    agent: &str,
    machine: Option<(&str, u32)>,
) -> Arc<NativeWarmPools> {
    NativeWarmPools::new(
        store,
        Arc::new(CodexAdapter::with_backend(
            PoolBackend(planner),
            CodexSandboxSpec::default(),
        )),
        agent.into(),
        Some(target().plan.spec.home),
        layer3_adapter::SandboxCapacity {
            cpu_millis: 2000,
            memory_mib: 8192,
        },
        1,
        machine.map(|(image, replicas)| (image.into(), replicas)),
    )
}

pub(super) async fn resize_to(pools: &NativeWarmPools, target: &PoolTarget, replicas: u32) {
    pools
        .resize(
            &operator(),
            &target.id,
            ResizeWarmPoolBody {
                expected_revision: target.revision as u64,
                target_replicas: replicas,
            },
        )
        .await
        .unwrap();
}

pub(super) fn only(mut rows: Vec<PoolTarget>) -> PoolTarget {
    assert_eq!(rows.len(), 1);
    rows.remove(0)
}

#[tokio::test]
async fn new_machine_release_keeps_the_operators_count_over_the_deployment_value() {
    let store = Arc::new(Targets::default());
    let agent = pinned("agent", 'a');
    let release = |machine: char| {
        deployment(
            store.clone(),
            Planner::default(),
            &agent,
            Some((&pinned("omarchy", machine), 0)),
        )
    };
    let first = release('1');
    first.ensure_default().await.unwrap();
    let seeded = only(store.machine(&pinned("omarchy", '1')));
    // No operator has resized a machine pool: the deployment value applies.
    assert_eq!(seeded.target_replicas, 0);
    assert_eq!(seeded.operator_replicas, None);
    resize_to(&first, &seeded, 2).await;

    let second = release('2');
    second.ensure_default().await.unwrap();
    let promoted = only(store.machine(&pinned("omarchy", '2')));
    assert_eq!(promoted.target_replicas, 2);
    assert_eq!(promoted.requested.target_replicas, 2);
    assert_eq!(promoted.operator_replicas.map(|c| c.replicas), Some(2));
    // Draining the superseded pool is not a new desired count.
    resize_to(&second, &only(store.machine(&pinned("omarchy", '1'))), 0).await;
    store.retire(&seeded.id);

    let third = release('3');
    third.ensure_default().await.unwrap();
    assert_eq!(
        only(store.machine(&pinned("omarchy", '3'))).target_replicas,
        2
    );
    // Restarting the same release reuses its target rather than reseeding it.
    third.ensure_default().await.unwrap();
    assert_eq!(store.machine(&pinned("omarchy", '3')).len(), 1);
}

#[tokio::test]
async fn operator_zero_is_carried_and_the_deployment_value_applies_before_any_resize() {
    let store = Arc::new(Targets::default());
    let agent = pinned("agent", 'a');
    let release = |machine: char| {
        deployment(
            store.clone(),
            Planner::default(),
            &agent,
            Some((&pinned("omarchy", machine), 4)),
        )
    };
    release('1').ensure_default().await.unwrap();
    let seeded = only(store.machine(&pinned("omarchy", '1')));
    assert_eq!(seeded.target_replicas, 4);
    let second = release('2');
    second.ensure_default().await.unwrap();
    let promoted = only(store.machine(&pinned("omarchy", '2')));
    assert_eq!(promoted.target_replicas, 4);
    assert_eq!(promoted.operator_replicas, None);
    resize_to(&second, &promoted, 0).await;
    store.retire(&seeded.id);
    store.retire(&promoted.id);
    release('3').ensure_default().await.unwrap();
    let carried = only(store.machine(&pinned("omarchy", '3')));
    assert_eq!(carried.target_replicas, 0);
    assert_eq!(carried.operator_replicas.map(|c| c.replicas), Some(0));
}

#[tokio::test]
async fn agent_and_machine_pools_never_carry_each_others_count() {
    let store = Arc::new(Targets::default());
    let release = |agent: char, machine: char| {
        deployment(
            store.clone(),
            Planner::default(),
            &pinned("agent", agent),
            Some((&pinned("omarchy", machine), 0)),
        )
    };
    let agent_pool = |image: char| {
        let rows = store.rows.lock().unwrap();
        let mut rows = rows
            .iter()
            .filter(|row| !row.machine && row.plan.spec.image.uri == pinned("agent", image));
        rows.next().cloned().unwrap()
    };
    let first = release('a', '1');
    first.ensure_default().await.unwrap();
    resize_to(&first, &agent_pool('a'), 7).await;
    assert_eq!(agent_pool('a').operator_replicas, None);
    let second = release('a', '2');
    second.ensure_default().await.unwrap();
    let machine = only(store.machine(&pinned("omarchy", '2')));
    assert_eq!(machine.target_replicas, 0);
    resize_to(&second, &machine, 5).await;
    // A new agent runtime keeps its deployment value, never the desktop count.
    release('b', '2').ensure_default().await.unwrap();
    let promoted = agent_pool('b');
    assert_eq!(promoted.target_replicas, 1);
    assert_eq!(promoted.operator_replicas, None);
}

#[tokio::test]
async fn earlier_binary_resize_of_the_newest_machine_release_is_carried() {
    let store = Arc::new(Targets::default());
    let agent = pinned("agent", 'a');
    let release = |machine: char| {
        deployment(
            store.clone(),
            Planner::default(),
            &agent,
            Some((&pinned("omarchy", machine), 0)),
        )
    };
    release('0').ensure_default().await.unwrap();
    release('1').ensure_default().await.unwrap();
    let drained = only(store.machine(&pinned("omarchy", '0')));
    let legacy = only(store.machine(&pinned("omarchy", '1')));
    {
        // An earlier binary advanced revisions without recording a choice:
        // the older release was drained, the newest one resized.
        let mut rows = store.rows.lock().unwrap();
        for row in rows.iter_mut() {
            if row.id == drained.id {
                (row.target_replicas, row.revision) = (0, 2);
                row.activated_at = Some(mongodb::bson::DateTime::from_millis(1));
            } else if row.id == legacy.id {
                (row.target_replicas, row.revision) = (3, 2);
                row.activated_at = Some(mongodb::bson::DateTime::from_millis(2));
            }
        }
    }
    release('2').ensure_default().await.unwrap();
    let promoted = only(store.machine(&pinned("omarchy", '2')));
    assert_eq!(promoted.target_replicas, 3);
    assert_eq!(promoted.operator_replicas.map(|c| c.replicas), Some(3));
    // The copied decision outlives the legacy target's retirement.
    store.retire(&drained.id);
    store.retire(&legacy.id);
    release('3').ensure_default().await.unwrap();
    assert_eq!(
        only(store.machine(&pinned("omarchy", '3'))).target_replicas,
        3
    );
}

#[tokio::test]
async fn concurrent_starters_insert_one_machine_target_with_the_carried_count() {
    let store = Arc::new(Targets::default());
    let agent = pinned("agent", 'a');
    let release = |machine: char| {
        deployment(
            store.clone(),
            Planner::default(),
            &agent,
            Some((&pinned("omarchy", machine), 0)),
        )
    };
    let first = release('1');
    first.ensure_default().await.unwrap();
    resize_to(&first, &only(store.machine(&pinned("omarchy", '1'))), 2).await;
    let (left, right) = (release('2'), release('2'));
    let (left, right) = tokio::join!(left.ensure_default(), right.ensure_default());
    left.unwrap();
    right.unwrap();
    let promoted = only(store.machine(&pinned("omarchy", '2')));
    assert_eq!(promoted.target_replicas, 2);
    assert_eq!(promoted.revision, 1);
}
