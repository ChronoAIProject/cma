use super::*;
use crate::store::native_warm_pools::released::historical_candidate_filter;
use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;

#[test]
fn retirement_sandbox_filter_excludes_settled_retired_and_keeps_quarantined_rows() {
    let filter = retirement_sandbox_filter();
    let nor = filter.get_array("$nor").unwrap();
    assert_eq!(nor.len(), 2);
    let released = nor[0].as_document().unwrap();
    assert_eq!(released.get_str("status").unwrap(), "retired");
    assert_eq!(released.get_str("record.status").unwrap(), "retired");
    assert!(released.get_bool("record.lifecycle.home.released").unwrap());
    assert_eq!(
        released
            .get_document(crate::store::sandbox_quarantine::FIELD)
            .unwrap(),
        &doc! {"$exists": false}
    );
    let homeless = nor[1].as_document().unwrap();
    assert_eq!(homeless.get_str("status").unwrap(), "retired");
    assert_eq!(homeless.get_str("record.status").unwrap(), "retired");
    assert_eq!(
        homeless.get("record.lifecycle.home"),
        Some(&mongodb::bson::Bson::Null)
    );
}

#[test]
fn release_order_prefers_live_targets_over_retired_same_timestamp_plans() {
    for machine in [false, true] {
        let order = release_order(machine);
        assert_eq!(order.get_i32("activated_at").unwrap(), -1);
        assert_eq!(order.get_i32("retired").unwrap(), 1);
        assert_eq!(order.get_i32("retiring").unwrap(), 1);
        assert_eq!(order.contains_key("machine_plan_activated_at"), machine);
    }
}

#[test]
fn historical_candidate_filter_checks_only_activated_images() {
    let filter = historical_candidate_filter(
        doc! {"plan.deployment": "test", "machine": {"$ne": true}},
        "registry.example/runtime@sha256:aaa",
    );
    assert_eq!(
        filter.get_str("plan.spec.image.uri").unwrap(),
        "registry.example/runtime@sha256:aaa"
    );
    assert_eq!(
        filter.get_document("activated_at").unwrap(),
        &doc! {"$type": "date"}
    );
    assert!(!filter.contains_key("$or"));
    assert!(!filter.contains_key("retiring"));
    assert!(!filter.contains_key("retired"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn same_image_standard_policy_change_retires_superseded_target_without_deadlock() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_std_policy_retire_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoNativeWarmPools::open(&db, "test").await.unwrap();

    let mut old_policy = crate::warm_pools::tests::target();
    old_policy.id = "std-old-policy".into();
    old_policy.activated_at = Some(DateTime::from_millis(1));
    old_policy.plan.config_sha256 = "a".repeat(64);
    let image = old_policy.plan.spec.image.uri.clone();
    store.insert(old_policy.clone()).await.unwrap();

    // Sole live target for the image must not retire.
    assert!(store
        .retirement_homes(&old_policy, &image)
        .await
        .unwrap()
        .is_none());

    // A replacement policy on the same image inherits activated_at = 1.
    let mut new_policy = old_policy.clone();
    new_policy.id = "std-new-policy".into();
    new_policy.plan.config_sha256 = "b".repeat(64);
    new_policy.plan.pod_policy.service_account = "next-service".into();
    new_policy.activated_at = None;
    new_policy.binding = None;
    store.insert(new_policy.clone()).await.unwrap();
    store.activate(&new_policy.id).await.unwrap();
    let new_policy = store.find(&new_policy.id).await.unwrap().unwrap();
    assert_eq!(new_policy.activated_at, old_policy.activated_at);

    // Superseded policy is now authorized to retire without release_settling deadlock.
    assert_eq!(
        store.retirement_homes(&old_policy, &image).await.unwrap(),
        Some(vec![])
    );
    let retiring = store.begin_retirement(&old_policy).await.unwrap();
    assert_eq!(
        store.retirement_homes(&retiring, &image).await.unwrap(),
        Some(vec![])
    );
    store.remove_retired(&retiring).await.unwrap();

    // Restart activation of the surviving replacement succeeds despite the retired tombstone.
    store.activate(&new_policy.id).await.unwrap();
    // And the surviving sole live target cannot retire itself.
    assert!(store
        .retirement_homes(&new_policy, &image)
        .await
        .unwrap()
        .is_none());

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_scan_skips_retired_released_sandboxes_and_retries_timed_out_candidate() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_scan_filter_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoNativeWarmPools::open(&db, "test").await.unwrap();

    let mut old = crate::warm_pools::tests::target();
    old.activated_at = Some(DateTime::from_millis(1));
    store.insert(old.clone()).await.unwrap();
    let mut current = old.clone();
    current.id = "current".into();
    current.plan.config_sha256 = "b".repeat(64);
    current.plan.spec.image.uri = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    current.activated_at = Some(DateTime::from_millis(2));
    let image = current.plan.spec.image.uri.clone();
    store.insert(current).await.unwrap();

    // Insert a retired+released Sandbox; it must not match the scan filter.
    let mut retired = active_sandbox("historical-retired");
    retired.status = SandboxStatus::Retired;
    retired.retired_at = Some(layer2_core::now_rfc3339());
    retired.runtime = None;
    let mut home =
        layer2_core::sandbox::SandboxHome::reserve(&retired.id, old.plan.spec.home.clone())
            .unwrap();
    home.released = true;
    retired.lifecycle.home = Some(Box::new(home));
    db.collection::<Document>("sandboxes")
        .insert_one(crate::store::sandboxes::sandbox_document(&retired, 0).unwrap())
        .await
        .unwrap();
    assert_eq!(
        documents(&store, "sandboxes", retirement_sandbox_filter())
            .await
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        store.retirement_homes(&old, &image).await.unwrap(),
        Some(vec![])
    );

    // A never-activated retired candidate is NOT historical and can be prepared again.
    let mut timed_out = old.clone();
    timed_out.id = "timed-out-candidate".into();
    timed_out.plan.config_sha256 = "c".repeat(64);
    timed_out.plan.spec.image.uri = format!("registry.example/runtime@sha256:{}", "c".repeat(64));
    timed_out.activated_at = None;
    timed_out.retiring = true;
    timed_out.retired = true;
    timed_out.target_replicas = 0;
    timed_out.lease = None;
    timed_out.lease_until = DateTime::from_millis(0);
    store.insert(timed_out.clone()).await.unwrap();

    let mut session = db.client().start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    assert!(!store
        .historical_candidate(false, &timed_out.plan.spec.image.uri, &mut session)
        .await
        .unwrap());
    assert!(store
        .historical_candidate(false, &old.plan.spec.image.uri, &mut session)
        .await
        .unwrap());
    let mut retry_target = timed_out.clone();
    retry_target.retiring = false;
    retry_target.retired = false;
    retry_target.target_replicas = 2;
    let candidate = layer2_core::released_runtime::CandidateRelease {
        image: timed_out.plan.spec.image.uri.clone(),
        observation_id: "retry-after-capacity".into(),
        state: layer2_core::released_runtime::CandidateState::Preparing,
        since: layer2_core::now_rfc3339(),
    };
    store
        .prepare_candidate(retry_target, &candidate, &mut session)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let prepared = store
        .prepared_candidate(false, &candidate)
        .await
        .unwrap()
        .unwrap();
    assert!(!prepared.retiring && !prepared.retired);
    assert_eq!(prepared.target_replicas, 2);
    assert!(prepared.binding.is_none());

    db.drop().await.unwrap();
}
