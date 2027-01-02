use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use super::k8s_api::{MEMBER, POD, PREFIX, VOLUME};
use layer2_core::{
    sandbox::WarmSandboxState,
    warm_pool::{WarmPoolLane, WarmPoolMode},
    SandboxId,
};
use layer3_adapter::agent_sandbox::{
    AgentSandboxClient, AgentSandboxPools, NativePoolBinding, NativePoolConfiguration,
    NativePoolControlV2, NativePoolSpec, PoolFenceMetadata, PoolReconcileSpec, PoolReconcileTrace,
    V2ClaimFence, V2ClaimRequest as ProviderClaim,
};
use mongodb::bson::{doc, Document};
use tokio::sync::watch;

use super::fixture::{
    home_policy, k8s_config, native_plan, payload_from_doc, run_in_fixture_thread, ColdAmEnv,
    CLUSTER_API_AUTHORITY,
};
use crate::{
    outbox::pool_claim_cleanup::{NativePoolCleanupBridge, PoolClaimCleanupEffects},
    sandbox::native_prepared::{
        PreparedPlans,
        worker_v2::{
            tests::test_routing, NativePreparedWorkerV2, PreparedBufferPort, PreparedBufferTargets,
        },
        PreparedReservationRunner,
    },
    store::{
        native_prepared::tests::{admit_existing_prepared, hold_second_ready_for_health},
        outbox_debts::{
            AttemptError, AttemptResult, ClaimOutcome, OutboxDebtStore, WriteDisposition,
            POOL_CLAIM_ADOPTED_EVIDENCE,
        },
        warm_pools_v2::{
            adapter_contract::{
                AbortedClaimAbsence, CachedPoolView, ClaimAuthority, DetachedHomeAuthority,
                NativePoolControlV2Port, V2ClaimRequest,
            },
            migrate_test_db,
            prepared_buffer::MongoPreparedBufferPort,
            MongoWarmPoolV2Store, PreparedRefillGuardInput, PromoteLaneCandidateInput,
            StageLaneCandidateInput, WarmPoolV2Store,
        },
    },
    warm_pools_v2::metrics::PreparedPassCause,
};

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn production_v2_refill_reaches_ready_and_transfers_exact_workspace_and_home() {
    run_in_fixture_thread("wpv2-prepared-admission", || exercise_refill(Case::Refresh));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI"]
fn production_v2_refill_quarantines_a_changed_home_receipt_for_cleanup() {
    run_in_fixture_thread("wpv2-prepared-cleanup", || {
        exercise_refill(Case::RejectHome)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI"]
fn damaged_predecessor_does_not_prevent_refill_in_its_lane() {
    run_in_fixture_thread("wpv2-isolated-refill", || {
        exercise_refill(Case::DamagedPredecessor)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn production_admission_refuses_an_expired_ready_proof_when_health_refuses() {
    run_in_fixture_thread("wpv2-prepared-refusal", || {
        exercise_refill(Case::RefuseHealth)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn production_admission_falls_back_when_the_ready_health_deadline_expires() {
    run_in_fixture_thread("wpv2-prepared-deadline", || {
        exercise_refill(Case::HealthDeadline)
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI and the layer4-runtime test binary"]
fn production_admission_refreshes_available_ready_while_another_is_leased() {
    run_in_fixture_thread("wpv2-prepared-second-ready", || {
        exercise_refill(Case::RefreshBesideHeld)
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    RejectHome,
    DamagedPredecessor,
    Refresh,
    RefreshBesideHeld,
    RefuseHealth,
    HealthDeadline,
}

async fn exercise_refill(case: Case) {
    let env = ColdAmEnv::start_with_legacy_pool(false).await;
    let database = env.client_a.database(&env.db_name);
    migrate_test_db(&database).await;
    let store = env.am_a.store.clone();
    let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(&store, "test"));
    let client = AgentSandboxClient::new(
        env.am_a.k8s_endpoint.kube_client(),
        k8s_config(),
        CLUSTER_API_AUTHORITY,
    )
    .unwrap();
    let controller = client.warm_pools().clone();
    let spec = NativePoolSpec {
        cold_canary: false,
        generation: 0,
        image: env.deployment.image.clone(),
        cpu_millis: 1000,
        memory_mib: 2048,
        home: home_policy(),
    };
    let planned = controller.plan(&spec).unwrap();
    let image = &planned.spec.image.uri;
    let pool_id = &planned.config_sha256;
    let lane = WarmPoolLane::Agent;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    pools
        .bootstrap_seed_lane_releases(Some(image), None, now)
        .await
        .unwrap();
    let binding = publish_agent_release(&pools, &controller, &planned, None, now).await;

    let plan = native_plan(image);
    let (_router, routing, wake) = test_routing("member-a");
    let buffer = Arc::new(MongoPreparedBufferPort::for_sandbox_store(
        store.clone(),
        pools.clone(),
        PreparedPlans {
            agent: Some(plan.clone()),
            machine: None,
        },
        env.am_a.adapter.clone(),
        "test",
    ));
    let adapter = Arc::new(FixturePool {
        controller: controller.clone(),
        binding,
        changed: watch::channel(0).0,
        changed_home: case == Case::RejectHome,
    });
    let worker = NativePreparedWorkerV2::new(
        pools.clone(),
        adapter.clone(),
        buffer.clone(),
        routing,
        wake.clone(),
        PreparedBufferTargets {
            agent: 1,
            machine: 0,
        },
    );
    let shard = [lane.shard_id()];
    let damaged = doc! {
        "_id":"prep-agent-damaged", "kind":"reservation", "state":"retiring",
        "image":image, "warm_pool_v2_detached_authority":{},
    };
    if case == Case::DamagedPredecessor {
        env.collection.insert_one(damaged.clone()).await.unwrap();
    }
    let first = worker
        .reconcile_once(PreparedPassCause::Consumption, &shard, now)
        .await
        .unwrap();
    if case == Case::RejectHome {
        assert_eq!(first.refilled, 0);
        assert_eq!(first.aborted, 1);
        assert_eq!(
            env.collection
                .count_documents(doc! {"kind":"reservation"})
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            pools
                .get_target(pool_id)
                .await
                .unwrap()
                .unwrap()
                .target
                .active_claims,
            1
        );
        let debt = database
            .collection::<mongodb::bson::Document>(
                cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
            )
            .find_one(doc! {"kind":"pool_claim_cleanup","status":"pending"})
            .await
            .unwrap()
            .unwrap();
        let payload = debt.get_document("payload").unwrap();
        assert_eq!(payload.get_str("pool_id").unwrap(), pool_id.as_str());
        assert_eq!(
            payload.get_str("last_known_sandbox_name").unwrap(),
            "warm-member"
        );
        assert!(!payload.get_str("claim_key").unwrap().is_empty());
        consume_cleanup(&env, &pools, pool_id, &debt, adapter, wake).await;
        env.cleanup().await;
        return;
    }
    assert_eq!(first.refilled, 1);
    assert_eq!(first.aborted, 0);
    if case == Case::DamagedPredecessor {
        assert_eq!(env.majority_doc("prep-agent-damaged").await, damaged);
        assert_eq!(
            env.collection
                .count_documents(doc! {"kind":"reservation","state":"preparing"})
                .await
                .unwrap(),
            1
        );
        env.cleanup().await;
        return;
    }
    let inserted = env.only_doc().await;
    let original = payload_from_doc(&inserted);
    assert_eq!(original.state, WarmSandboxState::Preparing);
    assert!(original.home.as_ref().unwrap().request.scope.is_some());
    assert!(original.runtime.is_none());
    assert_eq!(
        pools
            .get_target(pool_id)
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );
    let cleanup = database
        .collection::<mongodb::bson::Document>(
            cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS,
        )
        .find_one(doc! {"kind":"pool_claim_cleanup","sandbox_id":original.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cleanup.get_str("status").unwrap(), "settled");

    let mut ready = None;
    for _ in 0..8 {
        let summary = worker
            .reconcile_once(PreparedPassCause::Reflector, &shard, now)
            .await
            .unwrap();
        assert_eq!(summary.refilled, 0);
        let current = env.only_doc().await;
        let state = current.get_str("state").unwrap();
        if state == "ready" {
            ready = Some(current);
            break;
        }
        assert!(matches!(state, "preparing" | "installing"));
        // One pass can take the complete six-step path on an available runtime.
        // The fixture also allows a delayed startup receipt under load.
        let previous = inserted.get_i64("revision").unwrap();
        assert!(current.get_i64("revision").unwrap() <= previous + 12);
        env.make_due(original.id.as_str()).await;
    }
    let ready = ready.expect("v2 reservation must reach Ready in the bounded fixture");
    let prepared = payload_from_doc(&ready);
    assert_eq!(prepared.id, original.id);
    assert_eq!(prepared.home, original.home);
    assert!(ready.get_document("workspace_completion_v1").is_ok());
    assert!(
        store.install_prepared_ready_health(PreparedReservationRunner::new(
            env.am_a.adapter.clone(),
            "test",
        ))
    );
    let held = if case == Case::RefreshBesideHeld {
        buffer.advance_lane(lane, image, 2).await.unwrap();
        let target = env
            .collection
            .find_one(doc! {"_id":"target"})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(target.get_i32("target").unwrap(), 2);
        let held = hold_second_ready_for_health(&store, &plan).await;
        let row = env.majority_doc(held.as_str()).await;
        assert_eq!(row.get_str("state").unwrap(), "ready");
        assert!(row.get_str("lease_until").unwrap() > layer2_core::now_rfc3339().as_str());
        Some((held, row))
    } else {
        None
    };
    let original_status_reads = env
        .am_a
        .proxy
        .telemetry
        .status_requests
        .lock()
        .unwrap()
        .len();
    let now = SystemTime::now();
    let created_at = layer2_core::rfc3339_at(now - Duration::from_secs(120));
    let past = layer2_core::rfc3339_at(now - Duration::from_secs(60));
    let previous_fence = ready
        .get_document("lease_token")
        .unwrap()
        .get_i64("fence")
        .unwrap();
    let aged = env
        .collection
        .update_one(
            doc! {"_id":prepared.id.as_str(), "revision":ready.get_i64("revision").unwrap()},
            doc! {"$set":{
                "record.payload.created_at":created_at,
                "record.payload.updated_at":&past,
                "check_after":&past,
            }},
        )
        .await
        .unwrap();
    assert_eq!(aged.modified_count, 1);
    match case {
        Case::RefuseHealth => {
            env.am_a.adapter.refuse_next_prepared_health();
            let admitted = admit_existing_prepared(&store, &plan).await;
            assert_ne!(admitted.id, prepared.id);
            assert!(admitted.runtime.is_none());
            let rejected = env.only_doc().await;
            assert_eq!(rejected.get_str("state").unwrap(), "retiring");
            assert_eq!(
                rejected
                    .get_document("lease_token")
                    .unwrap()
                    .get_i64("fence")
                    .unwrap(),
                previous_fence + 1,
            );
            env.cleanup().await;
            return;
        }
        Case::HealthDeadline => {
            let (reached, release) = env.am_a.proxy.arm_before_status();
            let started = tokio::time::Instant::now();
            let admission = admit_existing_prepared(&store, &plan);
            tokio::pin!(admission);
            tokio::select! {
                reached = reached => reached.unwrap(),
                _ = &mut admission => panic!("admission completed before claiming Ready health"),
            }
            let admitted = tokio::time::timeout(Duration::from_secs(4), &mut admission)
                .await
                .expect("admission wait must be bounded");
            assert!(started.elapsed() >= Duration::from_secs(1));
            assert_ne!(admitted.id, prepared.id);
            assert!(admitted.runtime.is_none());
            let held = env.only_doc().await;
            assert_eq!(held.get_str("state").unwrap(), "ready");
            assert_eq!(
                held.get_i64("revision").unwrap(),
                ready.get_i64("revision").unwrap()
            );
            assert_eq!(
                held.get_document("lease_token")
                    .unwrap()
                    .get_i64("fence")
                    .unwrap(),
                previous_fence + 1
            );
            release.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(4), async {
                loop {
                    let refreshed = env.only_doc().await;
                    if refreshed.get_i64("revision").unwrap() > held.get_i64("revision").unwrap() {
                        assert_eq!(refreshed.get_str("state").unwrap(), "ready");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            env.cleanup().await;
            return;
        }
        Case::Refresh | Case::RefreshBesideHeld => {}
        Case::RejectHome | Case::DamagedPredecessor => unreachable!(),
    }
    let (reached, release) = env.am_a.proxy.arm_before_status();
    let admission = admit_existing_prepared(&store, &plan);
    tokio::pin!(admission);
    tokio::select! {
        reached = reached => reached.unwrap(),
        _ = &mut admission => panic!("admission completed before refreshing stale Ready"),
    }
    let refreshing = env.majority_doc(prepared.id.as_str()).await;
    assert_eq!(refreshing.get_str("state").unwrap(), "ready");
    assert_eq!(
        refreshing
            .get_document("lease_token")
            .unwrap()
            .get_i64("fence")
            .unwrap(),
        previous_fence + 1
    );
    release.send(()).unwrap();
    let admitted = admission.await;
    assert_eq!(admitted.id, prepared.id);
    let committed = env.majority_doc(prepared.id.as_str()).await;
    // Claim rebinds the same runtime at the committed transfer time.
    let mut expected_runtime = prepared.runtime.clone().unwrap();
    expected_runtime.bound_at = payload_from_doc(&committed).updated_at;
    assert_eq!(admitted.runtime, Some(expected_runtime));
    assert_eq!(admitted.lifecycle.home, prepared.home);
    if let Some((held, initial)) = held {
        assert_eq!(env.majority_doc(held.as_str()).await, initial);
    }
    assert_eq!(committed.get_str("state").unwrap(), "claimed");
    assert!(committed.get_i64("revision").unwrap() >= ready.get_i64("revision").unwrap() + 2);
    {
        let requests = env.am_a.proxy.telemetry.status_requests.lock().unwrap();
        assert_eq!(requests.len(), original_status_reads + 1);
        let probe = &requests[original_status_reads];
        assert_eq!(probe.sandbox_id, prepared.id.as_str());
        assert_eq!(
            probe.authority_fence,
            u64::try_from(previous_fence + 1).unwrap()
        );
    }
    assert_eq!(
        committed.get("workspace_completion_v1"),
        ready.get("workspace_completion_v1")
    );
    env.cleanup().await;
}

async fn publish_agent_release(
    pools: &MongoWarmPoolV2Store,
    controller: &AgentSandboxPools,
    planned: &NativePoolConfiguration,
    expected_release_seq: Option<u64>,
    now: i64,
) -> NativePoolBinding {
    let lane = WarmPoolLane::Agent;
    let pool_id = &planned.config_sha256;
    let image = &planned.spec.image.uri;
    let op_id = format!("stage:prepared-test:{pool_id}");
    let stage = pools
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane,
            expected_release_seq,
            pool_id: pool_id.clone(),
            target_image: image.clone(),
            isolation_profile_sha256:
                layer3_adapter::agent_sandbox::unrestricted_isolation_profile_sha256(),
            target_replicas: 1,
            configuration: Some(planned.clone()),
            op_id: op_id.clone(),
            owner_member: "member-a".into(),
            now_ms: now,
        })
        .await
        .unwrap();
    let release_seq = stage.candidate_target.target.release_seq;
    let status = controller
        .reconcile_pool_target_v2(
            &PoolReconcileSpec {
                config_sha256: planned.config_sha256.clone(),
                spec: planned.spec.clone(),
                pod_policy: planned.pod_policy.clone(),
                target_replicas: 1,
                fence: PoolFenceMetadata {
                    op_id: op_id.clone(),
                    op_fence: stage
                        .candidate_target
                        .target
                        .op_lease
                        .as_ref()
                        .unwrap()
                        .op_fence,
                    release_seq,
                },
            },
            &mut PoolReconcileTrace::default(),
        )
        .await
        .unwrap();
    pools
        .tx_promote_lane_candidate(&PromoteLaneCandidateInput {
            lane,
            expected_lane_fence: Some(stage.lane.release.op_lease.unwrap().op_fence),
            candidate_pool_id: pool_id.clone(),
            candidate_release_seq: release_seq,
            owner_member: "member-a".into(),
            cooldown_ms: 120_000,
            now_ms: now,
        })
        .await
        .unwrap();

    status.binding
}

async fn consume_cleanup(
    env: &ColdAmEnv,
    pools: &MongoWarmPoolV2Store,
    pool_id: &str,
    debt: &Document,
    adapter: Arc<FixturePool>,
    wake: crate::agent_manager::relay::WakeAfterCommit,
) {
    use cma_service_migrations::warm_pool_v2::POOL_CLAIM_LEASES;
    let database = env.client_a.database(&env.db_name);
    let payload = debt.get_document("payload").unwrap();
    let claim_key = payload.get_str("claim_key").unwrap();
    let claim_name = crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(
        payload.get_str("claim_name").unwrap(),
    );
    let claim_path = format!("{PREFIX}/sandboxclaims/{claim_name}");
    let lease = database.collection::<Document>(POOL_CLAIM_LEASES);
    let lease_filter = doc! {"_id":claim_key};
    let claim_uid = {
        let mut state = env.api.state.lock().unwrap();
        assert!(state.rows.contains_key(VOLUME));
        state.enable_foreground_claim_cleanup = true;
        state.rows[&claim_path]["metadata"]["uid"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let store = OutboxDebtStore::new(&database);
    let now = wait_for_cleanup_due(&database, debt.get_i64("next_attempt_at_ms").unwrap()).await;
    let bucket = layer2_core::sandbox_shard_id(debt.get_str("sandbox_id").unwrap());
    let row = store
        .due_in(&[bucket], now, 16)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.debt_key == debt.get_str("_id").unwrap())
        .unwrap();
    let ClaimOutcome::Claimed(mut claim) = store
        .claim_in(&row, "member-a", now, now + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected cleanup claim");
    };
    let effects = PoolClaimCleanupEffects {
        adapter: NativePoolCleanupBridge::port(adapter),
        wake,
    };
    let counted = lease.count_documents(lease_filter.clone()).await.unwrap();
    assert!(
        !effects
            .execute_fixture_claim(&store, &row, &mut claim, now + 1)
            .await
    );
    assert_eq!(
        lease.count_documents(lease_filter.clone()).await.unwrap(),
        counted
    );
    assert_eq!(
        pools
            .get_target(pool_id)
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        counted
    );
    assert_eq!(
        store
            .finish_claim(
                &claim,
                AttemptResult::Retry {
                    next_attempt_at_ms: now + 2,
                    error: AttemptError::Unavailable,
                },
                now + 1,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Pending)
    );
    let retry_at = wait_for_cleanup_due(&database, now + 2).await;
    let retry = store
        .due_in(&[bucket], retry_at, 16)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.debt_key == claim.debt_key)
        .unwrap();
    let ClaimOutcome::Claimed(mut successor) = store
        .claim_in(&retry, "member-b", retry_at, retry_at + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected successor cleanup claim");
    };
    assert!(successor.revision > claim.revision);
    assert!(
        effects
            .execute_fixture_claim(&store, &retry, &mut successor, retry_at + 1)
            .await
    );
    assert_eq!(lease.count_documents(lease_filter).await.unwrap(), 0);
    assert_eq!(
        pools
            .get_target(pool_id)
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );
    let final_debt = database
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find_one(doc! {"_id":debt.get_str("_id").unwrap()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(final_debt.get_str("status").unwrap(), "settled");
    assert_eq!(
        final_debt
            .get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        format!("k8s-claim-absent:{claim_name}:uid:{claim_uid}")
    );
    let state = env.api.state.lock().unwrap();
    for path in [claim_path.as_str(), MEMBER, POD, VOLUME] {
        assert!(!state.rows.contains_key(path), "{path} must be absent");
    }
    for path in [claim_path.as_str(), MEMBER, VOLUME] {
        assert!(state
            .calls
            .iter()
            .any(|(method, requested)| method == "GET" && requested == path));
    }
}

async fn wait_for_cleanup_due(database: &mongodb::Database, due: i64) -> i64 {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = database.run_command(doc! {"hello":1}).await.unwrap();
            let now = current
                .get_datetime("localTime")
                .unwrap()
                .timestamp_millis();
            if now >= due {
                return now;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Mongo clock must reach the scheduled cleanup")
}

#[path = "v2_predecessor_tests.rs"]
mod predecessor_tests;

// The provider mutation is real Layer 3 code backed by the same local test API
// as the cold-AM tests. The fixture supplies a fixed observation of its binding.
struct FixturePool {
    controller: AgentSandboxPools,
    binding: NativePoolBinding,
    changed: watch::Sender<u64>,
    changed_home: bool,
}

#[async_trait::async_trait]
impl NativePoolControlV2Port for FixturePool {
    fn select_cached(&self, image: &str, _: Option<WarmPoolLane>) -> Option<CachedPoolView> {
        self.get_cached(&self.binding.config_sha256)
            .filter(|view| view.image == image)
    }

    fn get_cached(&self, pool_id: &str) -> Option<CachedPoolView> {
        (pool_id == self.binding.config_sha256).then(|| CachedPoolView {
            pool_id: pool_id.into(),
            template_name: self.binding.template_name.clone(),
            pool_uid: (!self.binding.uid.is_empty()).then(|| self.binding.uid.clone()),
            template_uid: (!self.binding.template_uid.is_empty())
                .then(|| self.binding.template_uid.clone()),
            image: self.binding.spec.image.uri.clone(),
            lane: Some(WarmPoolLane::Agent),
            mode: WarmPoolMode::LaneDefault,
            spec_replicas: 1,
            ready_replicas: 1,
            op_fence: 1,
            observed_at_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        })
    }

    fn watch_changed(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    async fn claim_and_adopt_once(
        &self,
        request: &V2ClaimRequest,
    ) -> layer3_adapter::Result<DetachedHomeAuthority> {
        let mut fence = request.authority.fence.clone();
        fence.claim_name =
            crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(&fence.claim_name);
        let authority = self
            .controller
            .claim_and_adopt_once(&ProviderClaim {
                wait_for_member_ready: request.wait_for_member_ready,
                claim: layer3_adapter::agent_sandbox::NativePoolClaimRequest {
                    pool: self.binding.clone(),
                    home: request.home_volume_request.clone(),
                    runtime_generation: request.runtime_generation,
                },
                fence,
                bind_timeout: std::time::Duration::from_secs(30),
            })
            .await?;
        let receipt = authority.attachment.receipt.clone();
        Ok(DetachedHomeAuthority {
            claim_name: authority.origin.claim.name,
            claim_uid: authority.origin.claim.uid,
            sandbox_name: authority.origin.claim.sandbox_name.unwrap(),
            sandbox_uid: authority.origin.sandbox_uid,
            pvc_name: receipt.storage_reference.clone(),
            pvc_uid: if self.changed_home {
                "changed-pvc".into()
            } else {
                authority.origin.pvc_uid
            },
            pool_id: self.binding.config_sha256.clone(),
            image: self.binding.spec.image.uri.clone(),
            home_receipt: receipt,
            home_attachment: authority.attachment,
        })
    }

    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        name: &str,
        key: &str,
        checkpoint: &layer3_adapter::agent_sandbox::AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        let name = crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(name);
        use layer3_adapter::agent_sandbox::AbortedClaimAbsence as ProviderAbsence;
        match self
            .controller
            .delete_aborted_claim_and_confirm_absent(&name, key, checkpoint)
            .await?
        {
            ProviderAbsence::StillTerminating => Ok(AbortedClaimAbsence::StillTerminating),
            ProviderAbsence::NeedsCheckpoint(next) => {
                Ok(AbortedClaimAbsence::NeedsCheckpoint(next))
            }
            ProviderAbsence::ConfirmedAbsent { observed_claim_uid } => {
                let evidence_id = match observed_claim_uid.filter(|u| !u.is_empty()) {
                    Some(uid) => format!("k8s-claim-absent:{name}:uid:{uid}"),
                    None => format!("k8s-claim-absent:{name}"),
                };
                Ok(AbortedClaimAbsence::ConfirmedAbsent { evidence_id })
            }
        }
    }
}
