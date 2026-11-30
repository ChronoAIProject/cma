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
        assert_eq!(order.contains_key("agent_plan_activated_at"), !machine);
        if machine {
            assert_eq!(order.get_i32("machine_plan_activated_at").unwrap(), -1);
        } else {
            assert_eq!(order.get_i32("agent_plan_activated_at").unwrap(), -1);
        }
    }
}

#[test]
fn standard_policy_superseded_enforces_strict_asymmetric_generation_and_preserves_operator_sizes() {
    let mut old_policy = crate::warm_pools::tests::target();
    old_policy.id = "std-old".into();
    old_policy.activated_at = Some(DateTime::from_millis(10));
    old_policy.agent_plan_activated_at = Some(DateTime::from_millis(100));
    old_policy.plan.config_sha256 = "a".repeat(64);

    let mut new_policy = old_policy.clone();
    new_policy.id = "std-new".into();
    new_policy.agent_plan_activated_at = Some(DateTime::from_millis(101));
    new_policy.plan.config_sha256 = "b".repeat(64);
    new_policy.plan.pod_policy.service_account = "next-service".into();

    // Strict asymmetry: old is superseded by new, never the reverse.
    assert!(standard_policy_superseded(&old_policy, &new_policy));
    assert!(!standard_policy_superseded(&new_policy, &old_policy));
    assert!(!standard_policy_superseded(&new_policy, &new_policy));

    // Equal or missing selected generation refuses retirement for both sides.
    let mut tied = new_policy.clone();
    tied.agent_plan_activated_at = old_policy.agent_plan_activated_at;
    assert!(!standard_policy_superseded(&old_policy, &tied));
    assert!(!standard_policy_superseded(&tied, &old_policy));
    let mut ungenerated = new_policy.clone();
    ungenerated.agent_plan_activated_at = None;
    assert!(!standard_policy_superseded(&old_policy, &ungenerated));

    // A retiring or retired selected target cannot authorize retiring its predecessor.
    let mut retiring_selected = new_policy.clone();
    retiring_selected.retiring = true;
    assert!(!standard_policy_superseded(&old_policy, &retiring_selected));

    // An operator-configured extra size on the current policy stays protected,
    // while an operator-configured size on the old policy is superseded.
    let mut current_operator_size = new_policy.clone();
    current_operator_size.id = "std-new-large".into();
    current_operator_size.activated_at = None;
    current_operator_size.agent_plan_activated_at = None;
    current_operator_size.plan.config_sha256 = "c".repeat(64);
    current_operator_size.plan.spec.memory_mib *= 2;
    assert!(!standard_policy_superseded(
        &current_operator_size,
        &new_policy
    ));

    let mut old_operator_size = old_policy.clone();
    old_operator_size.id = "std-old-large".into();
    old_operator_size.activated_at = None;
    old_operator_size.agent_plan_activated_at = None;
    old_operator_size.plan.config_sha256 = "d".repeat(64);
    old_operator_size.plan.spec.memory_mib *= 2;
    assert!(standard_policy_superseded(&old_operator_size, &new_policy));
}

#[test]
fn standard_policy_superseded_retires_older_same_image_default_size_only_not_custom_or_tied() {
    let mut old_default = crate::warm_pools::tests::target();
    old_default.id = "std-default-old".into();
    old_default.activated_at = Some(DateTime::from_millis(10));
    old_default.agent_plan_activated_at = Some(DateTime::from_millis(100));
    old_default.plan.config_sha256 = "a".repeat(64);

    let mut new_default = old_default.clone();
    new_default.id = "std-default-new".into();
    new_default.agent_plan_activated_at = Some(DateTime::from_millis(101));
    new_default.plan.config_sha256 = "b".repeat(64);
    new_default.plan.spec.cpu_millis *= 2;
    new_default.plan.spec.memory_mib *= 2;

    // Older deployment-activated default size with shared activated_at is superseded; never reverse.
    assert!(standard_policy_superseded(&old_default, &new_default));
    assert!(!standard_policy_superseded(&new_default, &old_default));
    assert!(!standard_policy_superseded(&new_default, &new_default));

    // Legacy deployment-activated default (activated_at without agent_plan_activated_at) is superseded.
    let mut legacy_default = old_default.clone();
    legacy_default.id = "std-default-legacy".into();
    legacy_default.agent_plan_activated_at = None;
    assert!(standard_policy_superseded(&legacy_default, &new_default));
    assert!(!standard_policy_superseded(&new_default, &legacy_default));

    // Older activated_at with older agent_plan_activated_at is superseded; newer activated_at is refused.
    let mut older_activation = old_default.clone();
    older_activation.activated_at = Some(DateTime::from_millis(9));
    assert!(standard_policy_superseded(&older_activation, &new_default));
    let mut newer_activation = old_default.clone();
    newer_activation.activated_at = Some(DateTime::from_millis(11));
    assert!(!standard_policy_superseded(&newer_activation, &new_default));

    // Tied agent_plan_activated_at refuses both directions.
    let mut tied = new_default.clone();
    tied.agent_plan_activated_at = old_default.agent_plan_activated_at;
    assert!(!standard_policy_superseded(&old_default, &tied));
    assert!(!standard_policy_superseded(&tied, &old_default));

    // Operator-created custom size (unactivated) on the same policy is never superseded by size change.
    let mut custom_size = old_default.clone();
    custom_size.id = "std-custom-size".into();
    custom_size.activated_at = None;
    custom_size.agent_plan_activated_at = None;
    custom_size.plan.config_sha256 = "c".repeat(64);
    assert!(!standard_policy_superseded(&custom_size, &new_default));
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
    assert!(new_policy.agent_plan_activated_at.is_some());
    // Rollout settle grace applies to the newly selected Standard policy plan.
    assert!(store
        .retirement_homes(&old_policy, &image)
        .await
        .unwrap()
        .is_none());
    db.collection::<Document>(COLLECTION)
        .update_one(
            doc! {"_id": &new_policy.id},
            doc! {"$set": {"agent_plan_activated_at": DateTime::from_millis(2)}},
        )
        .await
        .unwrap();
    let new_policy = store.find(&new_policy.id).await.unwrap().unwrap();

    // Old policy cannot usurp selection or pass default pin check.
    assert!(matches!(
        store.activate(&old_policy.id).await,
        Err(WarmPoolError::Conflict)
    ));
    assert!(store
        .default_pin_conflicts(&old_policy.plan, false)
        .await
        .unwrap());
    assert!(!store
        .default_pin_conflicts(&new_policy.plan, false)
        .await
        .unwrap());

    // Superseded policy is now authorized to retire without release_settling deadlock.
    assert_eq!(
        store.retirement_homes(&old_policy, &image).await.unwrap(),
        Some(vec![])
    );
    assert!(store
        .retirement_homes(&new_policy, &image)
        .await
        .unwrap()
        .is_none());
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
async fn racing_managers_cannot_retire_both_same_image_standard_pools() {
    use crate::store::{
        commit_transaction, is_confirmed_body_retry, start_transaction,
        transaction_terminal::GuardedTerminal as _, CommitOutcome,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client_a = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let client_b = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_std_race_{}", uuid::Uuid::new_v4().simple());
    let db_a = client_a.database(&name);
    let db_b = client_b.database(&name);
    let store_a = MongoNativeWarmPools::open(&db_a, "test").await.unwrap();
    let store_b = MongoNativeWarmPools::open(&db_b, "test").await.unwrap();

    let mut p1 = crate::warm_pools::tests::target();
    p1.id = "std-policy-1".into();
    p1.activated_at = Some(DateTime::from_millis(1));
    p1.plan.config_sha256 = "a".repeat(64);
    let image = p1.plan.spec.image.uri.clone();
    store_a.insert(p1.clone()).await.unwrap();

    let mut p2 = p1.clone();
    p2.id = "std-policy-2".into();
    p2.plan.config_sha256 = "b".repeat(64);
    p2.plan.pod_policy.service_account = "policy-2-sa".into();
    p2.binding = None;
    store_a.insert(p2.clone()).await.unwrap();

    // Two legacy same-image Standard targets without policy generation cannot retire each other.
    assert!(matches!(
        store_a.begin_retirement(&p1).await,
        Err(WarmPoolError::Conflict)
    ));
    assert!(matches!(
        store_b.begin_retirement(&p2).await,
        Err(WarmPoolError::Conflict)
    ));

    // Activate P1; a second already-activated legacy target cannot usurp it,
    // while a fresh replacement policy P2 activates strictly above P1.
    store_a.activate(&p1.id).await.unwrap();
    assert!(matches!(
        store_b.activate(&p2.id).await,
        Err(WarmPoolError::Conflict)
    ));
    db_a.collection::<Document>(COLLECTION)
        .update_one(
            doc! {"_id": &p2.id},
            doc! {"$set": {"activated_at": mongodb::bson::Bson::Null}},
        )
        .await
        .unwrap();
    store_b.activate(&p2.id).await.unwrap();
    let p1 = store_a.find(&p1.id).await.unwrap().unwrap();
    let p2 = store_b.find(&p2.id).await.unwrap().unwrap();
    assert!(p2.agent_plan_activated_at > p1.agent_plan_activated_at);

    // Concurrent begin_retirement from two separate Manager clients: at most one retires.
    let (res_a, res_b) = tokio::join!(store_a.begin_retirement(&p1), store_b.begin_retirement(&p2));
    assert!(res_a.unwrap().retiring);
    assert!(matches!(res_b, Err(WarmPoolError::Conflict)));
    let after_p1 = store_a.find(&p1.id).await.unwrap().unwrap();
    let after_p2 = store_b.find(&p2.id).await.unwrap().unwrap();
    assert!(after_p1.retiring && !after_p2.retiring && !after_p2.retired);
    let raw_p2 = db_a
        .collection::<Document>(COLLECTION)
        .find_one(doc! {"_id": &p2.id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw_p2.get_i64("retirement_guard").unwrap(), 1);

    // Stale-snapshot transaction trying to retire P2 after P3 activates must conflict on fence.
    let mut p3 = p2.clone();
    p3.id = "std-policy-3".into();
    p3.plan.config_sha256 = "c".repeat(64);
    p3.plan.pod_policy.service_account = "policy-3-sa".into();
    p3.activated_at = None;
    p3.agent_plan_activated_at = None;
    store_a.insert(p3.clone()).await.unwrap();
    store_a.activate(&p3.id).await.unwrap();
    let p2_live = store_a.find(&p2.id).await.unwrap().unwrap();
    let p3_live = store_a.find(&p3.id).await.unwrap().unwrap();
    assert!(p3_live.agent_plan_activated_at > p2_live.agent_plan_activated_at);

    let mut stale = client_b.start_session().await.unwrap();
    start_transaction(&mut stale).await.unwrap();
    assert!(store_b
        .targets
        .find_one(doc! {"_id": &p2_live.id})
        .session(&mut stale)
        .await
        .unwrap()
        .is_some());
    // Concurrently fence/promote a newer image I2 and retire P3 while `stale` tries to retire P2.
    let mut next_image = p3_live.clone();
    next_image.id = "std-next-image".into();
    next_image.plan.config_sha256 = "d".repeat(64);
    next_image.plan.spec.image.uri = format!("registry.example/runtime@sha256:{}", "d".repeat(64));
    next_image.activated_at = Some(DateTime::from_millis(10));
    next_image.agent_plan_activated_at = Some(DateTime::from_millis(10));
    store_a.insert(next_image).await.unwrap();
    let retired_p3 = store_a.begin_retirement(&p3_live).await.unwrap();
    assert!(retired_p3.retiring);

    match standard_fence::begin_standard_in(&store_b, &p2_live, &mut stale).await {
        Err(standard_fence::BeginError::Driver(error)) if is_confirmed_body_retry(&error) => {
            let _ = stale.abort_guarded().await;
        }
        Err(standard_fence::BeginError::Authority(WarmPoolError::Conflict)) => {
            let _ = stale.abort_guarded().await;
        }
        Ok(_) => assert!(matches!(
            commit_transaction(&mut stale).await,
            CommitOutcome::Retry(_)
        )),
        Err(_) => panic!("expected write conflict or authority conflict on stale transaction"),
    }
    assert!(!store_b.find(&p2_live.id).await.unwrap().unwrap().retiring);
    assert_eq!(after_p2.plan.spec.image.uri, image);

    db_a.drop().await.unwrap();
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

    super::scan_filter_tests::assert_settlement_evidence_filters(&db, &store, &old, &image).await;
    super::superseded_home_tests::assert_retired_superseded_home_filter(&db, &store, &image).await;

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
