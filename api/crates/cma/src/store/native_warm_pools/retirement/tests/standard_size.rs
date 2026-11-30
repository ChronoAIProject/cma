use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn same_image_standard_default_size_change_retires_old_default_and_preserves_custom_size() {
    for legacy_old in [false, true] {
        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let db = client.database(&format!(
            "cma_std_size_retire_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let store = MongoNativeWarmPools::open(&db, "test").await.unwrap();

        let mut old_default = crate::warm_pools::tests::target();
        old_default.id = "std-default-old".into();
        old_default.plan.config_sha256 = "a".repeat(64);
        old_default.plan.spec.cpu_millis = 2000;
        old_default.plan.spec.memory_mib = 8192;
        old_default.requested.cpu_millis = 2000;
        old_default.requested.memory_mib = 8192;
        old_default.binding = None;
        let image = old_default.plan.spec.image.uri.clone();
        if legacy_old {
            old_default.activated_at = Some(DateTime::from_millis(1));
            old_default.agent_plan_activated_at = None;
            store.insert(old_default.clone()).await.unwrap();
        } else {
            store.insert(old_default.clone()).await.unwrap();
            store.activate(&old_default.id).await.unwrap();
        }
        let old_default = store.find(&old_default.id).await.unwrap().unwrap();
        assert!(old_default.activated_at.is_some());

        // Operator-created custom-size pool on the exact same image/policy stays unactivated.
        let mut custom = old_default.clone();
        custom.id = "std-custom-size".into();
        custom.activated_at = None;
        custom.agent_plan_activated_at = None;
        custom.plan.config_sha256 = "c".repeat(64);
        custom.plan.spec.cpu_millis = 6000;
        custom.plan.spec.memory_mib = 24576;
        custom.requested.cpu_millis = 6000;
        custom.requested.memory_mib = 24576;
        store.insert(custom.clone()).await.unwrap();

        // New default size on the same image activates under the deployment fence.
        let mut new_default = old_default.clone();
        new_default.id = "std-default-new".into();
        new_default.activated_at = None;
        new_default.agent_plan_activated_at = None;
        new_default.plan.config_sha256 = "b".repeat(64);
        new_default.plan.spec.cpu_millis = 4000;
        new_default.plan.spec.memory_mib = 16384;
        new_default.requested.cpu_millis = 4000;
        new_default.requested.memory_mib = 16384;
        store.insert(new_default.clone()).await.unwrap();
        store.activate(&new_default.id).await.unwrap();
        let new_default = store.find(&new_default.id).await.unwrap().unwrap();
        assert_eq!(new_default.activated_at, old_default.activated_at);
        assert!(new_default.agent_plan_activated_at.is_some());
        if let Some(old_at) = old_default.agent_plan_activated_at {
            assert!(new_default.agent_plan_activated_at.unwrap() > old_at);
        }

        // Rollout settle grace applies before retiring the superseded default size.
        assert!(store
            .retirement_drain_homes(&old_default, &image)
            .await
            .unwrap()
            .is_none());

        // Move both activation timestamps past RELEASE_SETTLE while preserving strict ordering.
        let rows = db.collection::<Document>(COLLECTION);
        rows.update_one(
            doc! {"_id": &old_default.id},
            doc! {"$set": {
                "activated_at": DateTime::from_millis(10),
                "agent_plan_activated_at": if legacy_old {
                    mongodb::bson::Bson::Null
                } else {
                    DateTime::from_millis(10).into()
                },
            }},
        )
        .await
        .unwrap();
        rows.update_one(
            doc! {"_id": &new_default.id},
            doc! {"$set": {
                "activated_at": DateTime::from_millis(10),
                "agent_plan_activated_at": DateTime::from_millis(11),
            }},
        )
        .await
        .unwrap();
        let old_default = store.find(&old_default.id).await.unwrap().unwrap();
        let new_default = store.find(&new_default.id).await.unwrap().unwrap();
        let custom = store.find(&custom.id).await.unwrap().unwrap();

        // Stale default cannot reactivate or pass default pin verification.
        assert!(matches!(
            store.activate(&old_default.id).await,
            Err(WarmPoolError::Conflict)
        ));
        assert!(store
            .default_pin_conflicts(&old_default.plan, false)
            .await
            .unwrap());
        assert!(!store
            .default_pin_conflicts(&new_default.plan, false)
            .await
            .unwrap());

        // Old default retires cleanly; new default and operator custom size are protected.
        assert_eq!(
            store
                .retirement_drain_homes(&old_default, &image)
                .await
                .unwrap(),
            drain_homes_only(vec![])
        );
        assert!(store
            .retirement_drain_homes(&new_default, &image)
            .await
            .unwrap()
            .is_none());
        assert!(store
            .retirement_drain_homes(&custom, &image)
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            store.begin_retirement(&new_default).await,
            Err(WarmPoolError::Conflict)
        ));
        assert!(matches!(
            store.begin_retirement(&custom).await,
            Err(WarmPoolError::Conflict)
        ));

        let retiring = store.begin_retirement(&old_default).await.unwrap();
        assert!(retiring.retiring);
        assert_eq!(retiring.target_replicas, 0);
        let raw_selected = rows
            .find_one(doc! {"_id": &new_default.id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(raw_selected.get_i64("retirement_guard").unwrap(), 1);
        store.remove_retired(&retiring).await.unwrap();
        assert!(store.find(&old_default.id).await.unwrap().unwrap().retired);

        // Surviving default restarts cleanly and operator custom size remains active.
        store.activate(&new_default.id).await.unwrap();
        let custom_after = store.find(&custom.id).await.unwrap().unwrap();
        assert!(!custom_after.retiring && !custom_after.retired);
        assert!(custom_after.activated_at.is_none());
        assert!(custom_after.agent_plan_activated_at.is_none());
        db.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ambiguous_same_image_standard_agent_plan_tie_blocks_retirement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_std_size_tie_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoNativeWarmPools::open(&db, "test").await.unwrap();

    let mut older = crate::warm_pools::tests::target();
    older.id = "std-older".into();
    older.activated_at = Some(DateTime::from_millis(10));
    older.agent_plan_activated_at = Some(DateTime::from_millis(50));
    older.plan.config_sha256 = "a".repeat(64);
    older.plan.spec.cpu_millis = 1000;
    older.plan.spec.memory_mib = 4096;
    older.binding = None;
    let image = older.plan.spec.image.uri.clone();
    store.insert(older.clone()).await.unwrap();

    let mut tied_a = older.clone();
    tied_a.id = "std-tied-a".into();
    tied_a.agent_plan_activated_at = Some(DateTime::from_millis(100));
    tied_a.plan.config_sha256 = "b".repeat(64);
    tied_a.plan.spec.cpu_millis = 2000;
    tied_a.plan.spec.memory_mib = 8192;
    store.insert(tied_a.clone()).await.unwrap();

    let mut tied_b = older.clone();
    tied_b.id = "std-tied-b".into();
    tied_b.agent_plan_activated_at = Some(DateTime::from_millis(100));
    tied_b.plan.config_sha256 = "c".repeat(64);
    tied_b.plan.spec.cpu_millis = 4000;
    tied_b.plan.spec.memory_mib = 16384;
    store.insert(tied_b.clone()).await.unwrap();

    // Shared (activated_at, agent_plan_activated_at) refuses retirement for all targets.
    for target in [&older, &tied_a, &tied_b] {
        assert!(store
            .retirement_drain_homes(target, &image)
            .await
            .unwrap()
            .is_none());
        assert!(matches!(
            store.begin_retirement(target).await,
            Err(WarmPoolError::Conflict)
        ));
    }
    assert!(matches!(
        store.activate(&tied_a.id).await,
        Err(WarmPoolError::Conflict)
    ));
    assert!(store
        .default_pin_conflicts(&tied_a.plan, false)
        .await
        .unwrap());

    // Even if activated_at differs across the same image, tied agent_plan_activated_at still blocks.
    db.collection::<Document>(COLLECTION)
        .update_one(
            doc! {"_id": &tied_b.id},
            doc! {"$set": {"activated_at": DateTime::from_millis(20)}},
        )
        .await
        .unwrap();
    let tied_b = store.find(&tied_b.id).await.unwrap().unwrap();
    assert!(store
        .retirement_drain_homes(&older, &image)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        store.begin_retirement(&older).await,
        Err(WarmPoolError::Conflict)
    ));
    assert!(matches!(
        store.activate(&tied_b.id).await,
        Err(WarmPoolError::Conflict)
    ));

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn same_image_standard_retirement_protects_matching_and_unpinned_admissions_not_new_size() {
    use crate::store::released_runtimes::MongoReleasedRuntimes;
    use crate::store::{LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore};
    use layer2_core::ids::SubjectId;
    use layer2_core::released_runtime::{ReleasedLane, ReleasedLaneRecord};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_std_size_admit_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let mut store = MongoNativeWarmPools::open(&db, "test").await.unwrap();
    let lanes = MongoReleasedRuntimes::open(&db, "test");
    lanes.initialize().await.unwrap();
    let lifecycle = MongoAgentLifecycleStore::open(&db).await.unwrap();

    let mut old_default = crate::warm_pools::tests::target();
    old_default.id = "std-old".into();
    old_default.activated_at = Some(DateTime::from_millis(10));
    old_default.agent_plan_activated_at = Some(DateTime::from_millis(10));
    old_default.plan.config_sha256 = "a".repeat(64);
    old_default.plan.spec.cpu_millis = 2000;
    old_default.plan.spec.memory_mib = 8192;
    old_default.binding = None;
    let image = old_default.plan.spec.image.uri.clone();
    lanes
        .bootstrap(
            ReleasedLaneRecord::bootstrap(
                ReleasedLane::Agent,
                image.clone(),
                &layer2_core::now_rfc3339(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store.released_lanes = Some(lanes);
    store.insert(old_default.clone()).await.unwrap();

    let mut new_default = old_default.clone();
    new_default.id = "std-new".into();
    new_default.agent_plan_activated_at = Some(DateTime::from_millis(20));
    new_default.plan.config_sha256 = "b".repeat(64);
    new_default.plan.spec.cpu_millis = 4000;
    new_default.plan.spec.memory_mib = 16384;
    store.insert(new_default).await.unwrap();

    let old_cap = layer3_adapter::SandboxCapacity {
        cpu_millis: 2000,
        memory_mib: 8192,
    };
    let new_cap = layer3_adapter::SandboxCapacity {
        cpu_millis: 4000,
        memory_mib: 16384,
    };
    let owner = SubjectId::new("std-admit-owner");
    let make_input = |desktop: bool, resolved_image: Option<String>, capacity| LifecycleInput {
        behavior: LifecycleBehavior::PromptRepository,
        managed_agent_instructions: None,
        setup_message: None,
        request: serde_json::from_value(serde_json::json!({
            "name": "Standard admission",
            "desktop": desktop,
        }))
        .unwrap(),
        resolved_image,
        capacity,
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    };

    // In-flight admissions for the NEW size (plain unpinned AND pinned desktop) must not block old pool.
    lifecycle
        .create(&owner, "new-plain", make_input(false, None, Some(new_cap)))
        .await
        .unwrap();
    lifecycle
        .create(
            &owner,
            "new-desktop",
            make_input(true, Some(image.clone()), Some(new_cap)),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .retirement_drain_homes(&old_default, &image)
            .await
            .unwrap(),
        drain_homes_only(vec![])
    );

    let ops = db.collection::<Document>("agent_lifecycle_operations");
    let assert_blocked = async |label: &str| match store
        .scan_retirement_drain(&old_default, &image)
        .await
        .unwrap()
    {
        RetirementScan::Blocked(failure) => {
            assert_eq!(failure.reason, "lifecycle_admission", "{label}")
        }
        _ => panic!("expected lifecycle_admission block for {label}"),
    };

    // Matching old-size plain unpinned Standard admission protects the old pool.
    lifecycle
        .create(&owner, "old-plain", make_input(false, None, Some(old_cap)))
        .await
        .unwrap();
    assert_blocked("matching-size plain admission").await;
    ops.update_many(
        doc! {"key": "old-plain"},
        doc! {"$set": {"status": "succeeded"}},
    )
    .await
    .unwrap();
    assert!(store
        .retirement_drain_homes(&old_default, &image)
        .await
        .unwrap()
        .is_some());

    // Matching old-size pinned desktop Standard admission protects the old pool.
    lifecycle
        .create(
            &owner,
            "old-desktop",
            make_input(true, Some(image.clone()), Some(old_cap)),
        )
        .await
        .unwrap();
    assert_blocked("matching-size desktop admission").await;
    ops.update_many(
        doc! {"key": "old-desktop"},
        doc! {"$set": {"status": "succeeded"}},
    )
    .await
    .unwrap();

    // Unpinned legacy admission (capacity: None) protects the old pool until completed.
    lifecycle
        .create(
            &owner,
            "legacy-unpinned",
            make_input(true, Some(image.clone()), None),
        )
        .await
        .unwrap();
    assert_blocked("unpinned legacy admission").await;
    ops.update_many(
        doc! {"key": "legacy-unpinned"},
        doc! {"$set": {"status": "succeeded"}},
    )
    .await
    .unwrap();

    assert_eq!(
        store
            .retirement_drain_homes(&old_default, &image)
            .await
            .unwrap(),
        drain_homes_only(vec![])
    );
    let retiring = store.begin_retirement(&old_default).await.unwrap();
    assert!(retiring.retiring);
    db.drop().await.unwrap();
}
