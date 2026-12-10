use super::super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn same_image_standard_default_size_change_retires_old_default_via_reconciler_and_keeps_custom_size(
) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_std_size_e2e_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = Arc::new(MongoNativeWarmPools::open(&db, "test").await.unwrap());
    let planner = resize::Planner::default();
    let image = resize::pinned("standard", 'a');
    let home = target().plan.spec.home;

    let make_service = |cpu_millis: u32, memory_mib: u32| {
        NativeWarmPools::new(
            store.clone(),
            Arc::new(layer3_adapter::codex::CodexAdapter::with_backend(
                resize::PoolBackend(planner.clone()),
                layer3_adapter::codex::CodexSandboxSpec::default(),
            )),
            image.clone(),
            Some(home.clone()),
            layer3_adapter::SandboxCapacity {
                cpu_millis,
                memory_mib,
            },
            2,
            None,
        )
    };

    // v1 deployment activates the original Standard default size (2000m / 8192Mi).
    let v1 = make_service(2000, 8192);
    v1.ensure_fixed_defaults().await.unwrap();
    let old_default = v1.active_default_target(&image, false).await.unwrap();
    assert!(old_default.activated_at.is_some());
    assert!(old_default.agent_plan_activated_at.is_some());

    // Operator explicitly configures a custom-size Standard pool (4000m / 16384Mi).
    let operator = Caller::new(
        layer2_core::SubjectId("operator".into()),
        layer2_core::Authorization::new([Capability::ConfigurePlatform]),
    );
    let custom_view = v1
        .configure(
            &operator,
            "custom-large",
            ConfigureWarmPoolBody {
                cpu_millis: 4000,
                memory_mib: 16384,
                target_replicas: 3,
            },
        )
        .await
        .unwrap();
    let custom = store.find(&custom_view.id).await.unwrap().unwrap();
    assert!(custom.activated_at.is_none());
    assert!(custom.agent_plan_activated_at.is_none());

    // Bind live provider status for old_default and custom so inventory and retirement can observe them.
    let rows = db.collection::<Document>("native_warm_pool_targets");
    for row in [&old_default, &custom] {
        let binding = resize::Planner::binding(&row.plan);
        rows.update_one(
            doc! {"_id": &row.id},
            doc! {"$set": {
                "binding": mongodb::bson::serialize_to_bson(&binding).unwrap(),
                "applied_revision": row.revision,
            }},
        )
        .await
        .unwrap();
        planner.inventory.lock().unwrap().push(NativePoolStatus {
            binding,
            desired_replicas: row.target_replicas,
            ready_replicas: row.target_replicas,
            observed: true,
        });
    }

    // v2 deployment changes default CPU/Memory on the SAME Standard image (3000m / 12288Mi).
    let v2 = make_service(3000, 12288);
    v2.ensure_fixed_defaults().await.unwrap();
    let new_default = v2.active_default_target(&image, false).await.unwrap();
    assert_eq!(new_default.activated_at, old_default.activated_at);
    assert!(new_default.agent_plan_activated_at > old_default.agent_plan_activated_at);
    let new_binding = resize::Planner::binding(&new_default.plan);
    rows.update_one(
        doc! {"_id": &new_default.id},
        doc! {"$set": {
            "binding": mongodb::bson::serialize_to_bson(&new_binding).unwrap(),
            "applied_revision": new_default.revision,
        }},
    )
    .await
    .unwrap();
    planner.inventory.lock().unwrap().push(NativePoolStatus {
        binding: new_binding,
        desired_replicas: new_default.target_replicas,
        ready_replicas: new_default.target_replicas,
        observed: true,
    });

    // Inventory projects old_default out of Current runtime pools while keeping new_default and custom current.
    let list = v2.list(&operator).await.unwrap();
    let view = |id: &str| list.items.iter().find(|item| item.id == id).unwrap();
    assert_eq!(view(&old_default.id).current_runtime, Some(false));
    assert_eq!(view(&new_default.id).current_runtime, Some(true));
    assert_eq!(view(&custom.id).current_runtime, Some(true));
    assert_eq!(
        list.default_claim_pool_id.as_deref(),
        Some(new_default.id.as_str())
    );
    assert_eq!(
        list.default_capacity_pool_id.as_deref(),
        Some(new_default.id.as_str())
    );

    // Expire the settle window on new_default, defer non-retiring reconciliation of new_default/custom
    // so reconcile_one claims old_default directly, and drive full retirement to tombstone.
    rows.update_one(
        doc! {"_id": &old_default.id},
        doc! {"$set": {
            "activated_at": DateTime::from_millis(10),
            "agent_plan_activated_at": DateTime::from_millis(10),
            "reconcile_after": DateTime::from_millis(0),
        }},
    )
    .await
    .unwrap();
    rows.update_one(
        doc! {"_id": &new_default.id},
        doc! {"$set": {
            "activated_at": DateTime::from_millis(10),
            "agent_plan_activated_at": DateTime::from_millis(20),
            "reconcile_after": DateTime::from_millis(i64::MAX),
        }},
    )
    .await
    .unwrap();
    rows.update_one(
        doc! {"_id": &custom.id},
        doc! {"$set": {"reconcile_after": DateTime::from_millis(i64::MAX)}},
    )
    .await
    .unwrap();

    // First reconcile pass fences admission and drains spares.
    assert!(v2.reconcile_one().await.unwrap());
    let drained = store.find(&old_default.id).await.unwrap().unwrap();
    assert!(drained.retiring && !drained.retired);
    assert_eq!(drained.target_replicas, 0);
    assert!(drained.error.is_none());

    // Second pass after provider confirms definition removal tombstones old_default.
    planner.definitions_removed.store(true, Ordering::SeqCst);
    rows.update_one(
        doc! {"_id": &old_default.id},
        doc! {"$set": {"reconcile_after": DateTime::from_millis(0)}},
    )
    .await
    .unwrap();
    assert!(v2.reconcile_one().await.unwrap());
    let retired = store.find(&old_default.id).await.unwrap().unwrap();
    assert!(retired.retiring && retired.retired);

    // Both the new default and the operator-created custom size remain active and untouched.
    let active_default = store.find(&new_default.id).await.unwrap().unwrap();
    assert!(!active_default.retiring && !active_default.retired);
    assert_eq!(active_default.target_replicas, 2);
    let active_custom = store.find(&custom.id).await.unwrap().unwrap();
    assert!(!active_custom.retiring && !active_custom.retired);
    assert_eq!(active_custom.target_replicas, 3);
    assert!(active_custom.activated_at.is_none());
    assert!(active_custom.agent_plan_activated_at.is_none());
    assert!(v2.current_plan(&active_custom).unwrap());

    db.drop().await.unwrap();
}
