use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES;

use crate::sandbox::native_prepared::worker_v2::PreparedSlotAdoption;
use layer3_adapter::HomeVolumeRequest;
use mongodb::bson::Bson;

use super::*;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI"]
fn predecessor_slot_recovers_its_open_guard_after_release_cutover() {
    run_in_fixture_thread("wpv2-predecessor-guard", || {
        exercise_prepared_claim(PreparedClaimCase::OpenPredecessor)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI"]
fn predecessor_slot_retires_its_adopted_home_after_release_cutover() {
    run_in_fixture_thread("wpv2-predecessor-adopted", || {
        exercise_prepared_claim(PreparedClaimCase::AdoptedPredecessor)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI"]
fn prepared_slot_commit_checks_stored_plan_before_adoption() {
    run_in_fixture_thread("wpv2-slot-snapshot", || {
        exercise_prepared_claim(PreparedClaimCase::StoredPlan)
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreparedClaimCase {
    OpenPredecessor,
    AdoptedPredecessor,
    StoredPlan,
}

async fn exercise_prepared_claim(case: PreparedClaimCase) {
    let adoption_committed = case == PreparedClaimCase::AdoptedPredecessor;
    let env = ColdAmEnv::start_with_legacy_pool(false).await;
    let database = env.client_a.database(&env.db_name);
    migrate_test_db(&database).await;
    let store = env.am_a.store.clone();
    let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(&store, "test"));
    let controller = AgentSandboxClient::new(
        env.am_a.k8s_endpoint.kube_client(),
        k8s_config(),
        CLUSTER_API_AUTHORITY,
    )
    .unwrap()
    .warm_pools()
    .clone();
    let mut spec = NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: env.deployment.image.clone(),
        cpu_millis: 1000,
        memory_mib: 2048,
        home: home_policy(),
    };
    let old = controller.plan(&spec).unwrap();
    let image = &old.spec.image.uri;
    let pool_id = &old.config_sha256;
    let lane = WarmPoolLane::Agent;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    pools
        .bootstrap_seed_lane_releases(Some(image), None, now)
        .await
        .unwrap();
    let binding = publish_agent_release(&pools, &controller, &old, None, now).await;
    let adapter = Arc::new(FixturePool {
        controller: controller.clone(),
        binding,
        changed: watch::channel(0).0,
        changed_home: false,
    });
    let sandbox = SandboxId(format!(
        "prep-{}-{}",
        lane.as_str(),
        uuid::Uuid::new_v4().simple()
    ));
    let home_volume_request = HomeVolumeRequest {
        volume_id: format!("home-{}", sandbox.as_str()),
        sandbox_id: sandbox.as_str().into(),
        policy: spec.home.clone(),
        scope: None,
    };
    let expected_home = home_volume_request.clone();
    let guarded = pools
        .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
            sandbox_id: sandbox.clone(),
            op_id: format!("prepared-refill:{}", sandbox.as_str()),
            op_fence: 1,
            generation: 1,
            pool_id: pool_id.clone(),
            now_ms: now,
        })
        .await
        .unwrap();
    let authority = adapter
        .claim_and_adopt_once(&V2ClaimRequest {
            wait_for_member_ready: true,
            sandbox_id: sandbox.as_str().to_owned(),
            pool_id: pool_id.clone(),
            template_name: adapter.binding.template_name.clone(),
            authority: ClaimAuthority {
                pool_id: pool_id.clone(),
                sandbox_id: sandbox.as_str().to_owned(),
                fence: V2ClaimFence {
                    op_id: guarded.op_id.clone(),
                    op_fence: guarded.op_fence,
                    claim_key: guarded.claim_key.clone(),
                    claim_name: guarded.claim_name.clone(),
                },
            },
            home_volume_request,
            runtime_generation: 1,
        })
        .await
        .unwrap();
    assert_eq!(authority.home_attachment.request, expected_home);
    if case == PreparedClaimCase::StoredPlan {
        let buffer = MongoPreparedBufferPort::for_sandbox_store(
            store,
            pools.clone(),
            PreparedPlans {
                agent: Some(native_plan(image)),
                machine: None,
            },
            env.am_a.adapter.clone(),
            "test",
        );
        buffer.sync_target(lane, image, 1).await.unwrap();
        let target_key = doc! { "_id": "target" };
        let target = env
            .collection
            .find_one(target_key.clone())
            .await
            .unwrap()
            .unwrap();
        let plan = target.get_document("plan").unwrap();
        let mut other_number = plan.clone();
        let profile = other_number
            .get_document_mut("warm")
            .unwrap()
            .get_document_mut("profile")
            .unwrap();
        let revision = match profile.get("revision").unwrap() {
            Bson::Int32(n) => f64::from(*n),
            Bson::Int64(n) => *n as f64,
            value => panic!("expected the stored integer profile revision, got {value:?}"),
        };
        profile.insert("revision", Bson::Double(revision));

        let debts = database.collection::<Document>(OUTBOX_DEBTS);
        let leases = database.collection::<Document>(POOL_CLAIM_LEASES);
        let lanes =
            database.collection::<Document>(cma_service_migrations::warm_pool_v2::LANE_RELEASES);
        let pool_targets = database
            .collection::<Document>(cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2);
        let debt_key = doc! { "_id": &guarded.debt_key };
        let lease_key = doc! { "_id": &guarded.claim_key };
        let pool_key = doc! { "_id": pool_id };
        let lane_key = doc! { "_id": "agent" };
        let reservation_key = doc! { "_id": sandbox.as_str() };
        let stored_debt = debts.find_one(debt_key.clone()).await.unwrap().unwrap();
        let stored_lease = leases.find_one(lease_key.clone()).await.unwrap().unwrap();
        let stored_pool = pool_targets
            .find_one(pool_key.clone())
            .await
            .unwrap()
            .unwrap();
        let stored_lane = lanes.find_one(lane_key.clone()).await.unwrap().unwrap();
        let slot = || PreparedSlotAdoption {
            lane,
            sandbox_id: &sandbox,
            image,
            authority: &authority,
            claim: &guarded,
            now_ms: now,
        };
        for (field, value) in [
            ("plan", Bson::Array(vec![Bson::Document(plan.clone())])),
            ("plan", Bson::Document(other_number)),
            ("document_schema_version", Bson::Double(0.0)),
        ] {
            let mut damaged = target.clone();
            damaged.insert(field, value);
            env.collection
                .replace_one(target_key.clone(), damaged.clone())
                .bypass_document_validation(true)
                .await
                .unwrap();
            let refusal = buffer
                .commit_claimed_slot(pools.as_ref(), slot())
                .await
                .unwrap_err();
            assert!(refusal.contains("prepared_target_"), "{field}: {refusal}");
            assert_eq!(
                env.collection.find_one(target_key.clone()).await.unwrap(),
                Some(damaged)
            );
            assert!(env
                .collection
                .find_one(reservation_key.clone())
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                debts.find_one(debt_key.clone()).await.unwrap().as_ref(),
                Some(&stored_debt)
            );
            assert_eq!(
                leases.find_one(lease_key.clone()).await.unwrap().as_ref(),
                Some(&stored_lease)
            );
            assert_eq!(
                pool_targets
                    .find_one(pool_key.clone())
                    .await
                    .unwrap()
                    .as_ref(),
                Some(&stored_pool)
            );
            assert_eq!(
                lanes.find_one(lane_key.clone()).await.unwrap().as_ref(),
                Some(&stored_lane)
            );
        }
        env.collection
            .replace_one(target_key, target)
            .await
            .unwrap();
        assert_eq!(
            buffer
                .commit_claimed_slot(pools.as_ref(), slot())
                .await
                .unwrap()
                .as_deref(),
            Some(pool_id.as_str())
        );
        assert!(env
            .collection
            .find_one(reservation_key)
            .await
            .unwrap()
            .is_some());
        assert!(leases.find_one(lease_key).await.unwrap().is_none());
        assert_eq!(
            debts
                .find_one(debt_key)
                .await
                .unwrap()
                .unwrap()
                .get_document("settlement")
                .unwrap()
                .get_str("evidence_id")
                .unwrap(),
            POOL_CLAIM_ADOPTED_EVIDENCE,
        );
        env.cleanup().await;
        return;
    }

    let encoded = mongodb::bson::serialize_to_document(&authority).unwrap();
    let damaged = doc! {
        "_id":"prep-agent-damaged", "kind":"reservation", "state":"retiring",
        "image":image, "warm_pool_v2_detached_authority":{},
    };
    env.collection.insert_one(damaged.clone()).await.unwrap();
    // Exact row written by the predecessor, which inserted before settling adoption.
    env.collection
        .insert_one(doc! {
            "_id":sandbox.as_str(), "kind":"reservation", "state":"bootstrapping",
            "image":image, "warm_pool_v2_detached_authority":&encoded,
            "created_at_ms":now, "updated_at_ms":now,
        })
        .await
        .unwrap();
    if adoption_committed {
        assert_eq!(
            pools
                .tx_commit_prepared_adoption(&guarded.claim_key, &guarded.debt_key, now)
                .await
                .unwrap()
                .as_deref(),
            Some(pool_id.as_str())
        );
    }
    let debts = database.collection::<Document>(OUTBOX_DEBTS);
    let original_filter = doc! {"_id":&guarded.debt_key};
    let original = debts
        .find_one(original_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        original.get_str("status").unwrap(),
        if adoption_committed {
            "settled"
        } else {
            "guard_pending"
        }
    );
    if adoption_committed {
        assert_eq!(
            original
                .get_document("settlement")
                .unwrap()
                .get_str("evidence_id")
                .unwrap(),
            POOL_CLAIM_ADOPTED_EVIDENCE
        );
    }

    spec.image.uri = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let next = controller.plan(&spec).unwrap();
    assert_ne!(next.config_sha256, *pool_id);
    let seq = pools
        .get_lane_release(lane)
        .await
        .unwrap()
        .unwrap()
        .release
        .release_seq;
    publish_agent_release(&pools, &controller, &next, Some(seq), now).await;

    drop(pools);
    let new_image = &next.spec.image.uri;
    let follower = Arc::new(
        env.am_b
            .store
            .as_ref()
            .clone()
            .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
                new_image.clone(),
                None,
            ))),
    );
    let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(&follower, "test"));
    let buffer = Arc::new(MongoPreparedBufferPort::for_sandbox_store(
        follower,
        pools.clone(),
        PreparedPlans {
            agent: Some(native_plan(new_image)),
            machine: None,
        },
        env.am_b.adapter.clone(),
        "test",
    ));
    let (_router, routing, wake) = test_routing("member-b");
    let worker = NativePreparedWorkerV2::new(
        pools.clone(),
        adapter.clone(),
        buffer,
        routing,
        wake.clone(),
        PreparedBufferTargets {
            agent: 0,
            machine: 0,
        },
    );
    let shard = [lane.shard_id()];
    let query =
        doc! {"sandbox_id":sandbox.as_str(), "kind":"pool_claim_cleanup", "status":"pending"};
    let retained_claims = if adoption_committed { 0 } else { 1 };
    let reservation = env.majority_doc(sandbox.as_str()).await;
    for field in ["claim_uid", "last_known_sandbox_uid", "last_known_pvc_uid"] {
        let mut conflicting = original.clone();
        conflicting
            .get_document_mut("payload")
            .unwrap()
            .insert(field, "replacement");
        debts
            .replace_one(original_filter.clone(), conflicting.clone())
            .await
            .unwrap();
        worker
            .reconcile_once(PreparedPassCause::Reflector, &shard, now)
            .await
            .unwrap();
        assert_eq!(debts.count_documents(query.clone()).await.unwrap(), 0);
        assert_eq!(env.majority_doc(sandbox.as_str()).await, reservation);
        assert_eq!(
            debts
                .find_one(original_filter.clone())
                .await
                .unwrap()
                .unwrap(),
            conflicting
        );
    }
    // A stored Sandbox with the ID of the row owns it. The pass writes nothing, also with a damaged cleanup.
    let sandboxes = database.collection::<Document>("sandboxes");
    sandboxes
        .insert_one(doc! {"_id":sandbox.as_str()})
        .await
        .unwrap();
    let mut damaged_guard = original.clone();
    damaged_guard.insert("payload", "damaged");
    for (guard, damaged) in [(damaged_guard, true), (original.clone(), false)] {
        // Seed the intentionally malformed row without changing the collection validator.
        let installed = debts
            .replace_one(original_filter.clone(), guard.clone())
            .bypass_document_validation(damaged)
            .await
            .unwrap();
        assert_eq!(installed.matched_count, 1);
        worker
            .reconcile_once(PreparedPassCause::Reflector, &shard, now)
            .await
            .unwrap();
        assert_eq!(debts.count_documents(query.clone()).await.unwrap(), 0);
        assert_eq!(env.majority_doc(sandbox.as_str()).await, reservation);
        assert_eq!(
            debts.find_one(original_filter.clone()).await.unwrap(),
            Some(guard)
        );
    }
    let owner = doc! {"_id":sandbox.as_str()};
    assert_eq!(
        sandboxes.find_one(owner.clone()).await.unwrap(),
        Some(owner.clone())
    );
    sandboxes.delete_one(owner).await.unwrap();
    for cause in [PreparedPassCause::Startup, PreparedPassCause::Reflector] {
        let summary = worker.reconcile_once(cause, &shard, now).await.unwrap();
        assert_eq!(summary.refilled, 0);
        assert_eq!(debts.count_documents(query.clone()).await.unwrap(), 1);
        let row = env.majority_doc(sandbox.as_str()).await;
        assert_eq!(row.get_str("state").unwrap(), "retiring");
        assert_eq!(
            row.get_document("warm_pool_v2_detached_authority").unwrap(),
            &encoded
        );
        assert_eq!(
            pools
                .get_target(pool_id)
                .await
                .unwrap()
                .unwrap()
                .target
                .active_claims,
            retained_claims
        );
    }
    let leases = database.collection::<Document>(POOL_CLAIM_LEASES);
    assert_eq!(
        leases
            .count_documents(doc! {"_id":&guarded.claim_key})
            .await
            .unwrap(),
        retained_claims
    );
    let debt = debts.find_one(query).await.unwrap().unwrap();
    assert_eq!(
        debt.get_str("_id").unwrap() == guarded.debt_key,
        !adoption_committed
    );
    let payload = debt.get_document("payload").unwrap();
    assert_eq!(payload.get_str("claim_name").unwrap(), guarded.claim_name);
    assert_eq!(payload.get_str("claim_key").unwrap(), guarded.claim_key);
    assert_eq!(
        payload.get_str("last_known_sandbox_name").unwrap(),
        authority.sandbox_name
    );
    assert_eq!(payload.get_str("claim_uid").unwrap(), authority.claim_uid);
    assert_eq!(
        payload.get_str("last_known_sandbox_uid").unwrap(),
        authority.sandbox_uid
    );
    assert_eq!(
        payload.get_str("last_known_pvc_uid").unwrap(),
        authority.pvc_uid
    );
    consume_cleanup(&env, &pools, pool_id, &debt, adapter, wake).await;

    // A settled receipt for a replacement must leave the original reservation intact.
    let debt_key = doc! {"_id":debt.get_str("_id").unwrap()};
    let settled = debts.find_one(debt_key.clone()).await.unwrap().unwrap();
    let evidence = settled
        .get_document("settlement")
        .unwrap()
        .get_str("evidence_id")
        .unwrap();
    let wrong_uid = format!("k8s-claim-absent:{}:uid:replacement", authority.claim_name);
    debts
        .update_one(
            debt_key.clone(),
            doc! {"$set":{"settlement.evidence_id":wrong_uid}},
        )
        .await
        .unwrap();
    let held = env.majority_doc(sandbox.as_str()).await;
    worker
        .reconcile_once(PreparedPassCause::Reflector, &shard, now)
        .await
        .unwrap();
    assert_eq!(env.majority_doc(sandbox.as_str()).await, held);
    debts
        .update_one(debt_key, doc! {"$set":{"settlement.evidence_id":evidence}})
        .await
        .unwrap();
    worker
        .reconcile_once(PreparedPassCause::Reflector, &shard, now)
        .await
        .unwrap();
    assert!(env
        .collection
        .find_one(doc! {"_id":sandbox.as_str()})
        .await
        .unwrap()
        .is_none());
    assert_eq!(env.majority_doc("prep-agent-damaged").await, damaged);
    assert_eq!(
        debts
            .count_documents(doc! {"sandbox_id":"prep-agent-damaged"})
            .await
            .unwrap(),
        0
    );
    let final_guard = debts.find_one(original_filter).await.unwrap().unwrap();
    if adoption_committed {
        assert_eq!(final_guard, original);
    } else {
        assert_eq!(final_guard.get_str("status").unwrap(), "settled");
    }
    env.cleanup().await;
}
