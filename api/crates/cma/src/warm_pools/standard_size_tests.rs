use super::super::*;

fn standard_service(
    target: PoolTarget,
    default_cpu: u32,
    default_mem: u32,
) -> (Arc<NativeWarmPools>, Arc<Memory>) {
    let calls = Arc::new(Mutex::new(vec![]));
    let provider = Provider {
        calls: calls.clone(),
        original: target.plan.clone(),
        refuse_replaced_uid: AtomicBool::new(false),
        retired: AtomicBool::new(false),
    };
    let mut stored = target;
    stored.binding = Some(provider.binding());
    let home = stored.plan.spec.home.clone();
    let image = stored.plan.spec.image.uri.clone();
    let store = Arc::new(Memory {
        target: Mutex::new(stored),
        bind_response_loss: AtomicBool::new(false),
        retirement_block: Mutex::new(std::collections::VecDeque::new()),
        drain_block: Mutex::new(std::collections::VecDeque::new()),
        calls,
    });
    let adapter = layer3_adapter::codex::CodexAdapter::with_backend(
        resize::PoolBackend(provider),
        layer3_adapter::codex::CodexSandboxSpec::default(),
    );
    let service = NativeWarmPools::new(
        store.clone(),
        Arc::new(adapter),
        image,
        Some(home),
        layer3_adapter::SandboxCapacity {
            cpu_millis: default_cpu,
            memory_mib: default_mem,
        },
        1,
        None,
    );
    (service, store)
}

#[tokio::test]
async fn supervision_retires_superseded_same_image_standard_default_and_keeps_custom_size() {
    let mut base = target();
    base.plan.spec.image = deployment_image(base.plan.spec.image.uri);
    base.plan.spec.cpu_millis = 1000;
    base.plan.spec.memory_mib = 4096;
    base.requested.cpu_millis = 1000;
    base.requested.memory_mib = 4096;

    // Modern and legacy deployment-activated defaults on an old CPU or Memory size retire.
    for (activated, plan_activated, cpu, mem) in [
        (Some(10), Some(10), 2000, 4096),
        (Some(10), Some(10), 1000, 8192),
        (Some(10), None, 2000, 8192),
    ] {
        let mut old_default = base.clone();
        old_default.activated_at = activated.map(mongodb::bson::DateTime::from_millis);
        old_default.agent_plan_activated_at =
            plan_activated.map(mongodb::bson::DateTime::from_millis);
        let (service, store) = standard_service(old_default.clone(), cpu, mem);
        assert!(!service.current_plan(&old_default).unwrap());
        assert!(service.reconcile_one().await.unwrap());
        let calls = store.calls.lock().unwrap().clone();
        assert!(
            calls.iter().any(|call| call == "persist-retiring"),
            "expected retirement for ({cpu}, {mem}), got {calls:?}"
        );
        assert!(store.target.lock().unwrap().retiring);
        assert_eq!(store.target.lock().unwrap().target_replicas, 0);

        let operator = Caller::new(
            layer2_core::SubjectId("operator".into()),
            layer2_core::Authorization::new([Capability::ConfigurePlatform]),
        );
        let err = service
            .resize(
                &operator,
                &old_default.id,
                ResizeWarmPoolBody {
                    expected_revision: old_default.revision as u64,
                    target_replicas: 4,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(err, WarmPoolError::Conflict);
    }

    // Operator-created custom-size Standard pool (unactivated) stays active and reconciles normally.
    let mut custom_size = base;
    custom_size.activated_at = None;
    custom_size.agent_plan_activated_at = None;
    let (service, store) = standard_service(custom_size.clone(), 2000, 8192);
    assert!(service.current_plan(&custom_size).unwrap());
    assert!(service.reconcile_one().await.unwrap());
    let calls = store.calls.lock().unwrap().clone();
    assert!(
        !calls.iter().any(|call| call == "persist-retiring"),
        "operator custom size must not retire, got {calls:?}"
    );
    assert!(calls.iter().any(|call| call == "resize:3"));
    assert!(!store.target.lock().unwrap().retiring);
    assert_eq!(store.target.lock().unwrap().target_replicas, 3);
}
