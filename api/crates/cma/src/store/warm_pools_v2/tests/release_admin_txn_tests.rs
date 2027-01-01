//! Live-MongoDB 8.0.13 tests for lane releases, candidate preemption/cutover, cold ensure, and admin idempotency.

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use cma_pools::mutation_permit_bridge::MutationPermitStore as _;
use cma_service_migrations::warm_pool_v2::{LANE_RELEASES, WARM_POOL_TARGETS_V2};
use layer2_core::warm_pool::{
    PermitAdmission, PoolMutationPermit, PoolOpKind, WarmPoolLane, WarmPoolMode, WarmPoolStatus,
    CANDIDATE_PREWARM_DEADLINE_MS, DEFAULT_SUPERSEDED_COOLDOWN_MS, MAX_TARGET_REPLICAS,
};
use mongodb::bson::{doc, Document};

use super::{now_ms, open_migrated_test_db, profile_sha256};
use crate::store::warm_pools_v2::{
    types::AdminOpSettlementKey, AdminAdmitOutcome, AdminPoolWriteKind, AdminPoolWriteRequest,
    EnsureColdTargetInput, OpLeaseTakeoverOutcome, PoolStatusTransitionInput,
    PromoteLaneCandidateInput, ReconcileObservation, StageLaneCandidateInput, WarmPoolV2Store as _,
    WarmPoolV2StoreError,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_provider_permit_and_pool_removal_exclude_each_other() {
    let (db, store) = open_migrated_test_db("wp2_permit_removal").await;
    let now = now_ms();
    let pool = "permit-removal-pool";
    let row = super::synthetic_pool_target(
        WarmPoolLane::Agent,
        pool,
        "example.invalid/agent:v1",
        WarmPoolMode::OnDemandCold,
        WarmPoolStatus::Draining,
        now,
    );
    db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .insert_one(super::encode_target(&row).unwrap())
        .await
        .unwrap();
    let lease = row.target.op_lease.as_ref().unwrap();
    let permit = PoolMutationPermit {
        permit_id: "first-attempt".into(),
        op_id: lease.op_id.clone(),
        op_fence: lease.op_fence,
        owner_member: lease.owner_member.clone(),
        admitted_at_ms: now,
        target_replicas: 0,
    };
    let competing = PoolMutationPermit {
        permit_id: "other-attempt".into(),
        ..permit.clone()
    };
    let remove = PoolStatusTransitionInput {
        expected_selected: None,
        pool_id: pool.into(),
        expected_revision: row.revision,
        expected_fence: Some(lease.op_fence),
        from: WarmPoolStatus::Draining,
        to: WarmPoolStatus::Removing,
        retire_eligible_after_ms: None,
        now_ms: now,
    };

    assert_eq!(
        store
            .admit_mutation(pool, lease, &permit, 1, now)
            .await
            .unwrap(),
        PermitAdmission::Admitted,
    );
    assert_eq!(
        store
            .admit_mutation(pool, lease, &competing, 1, now)
            .await
            .unwrap(),
        PermitAdmission::Pending(permit.clone()),
    );
    assert!(!store
        .settle_mutation(pool, &competing.permit_id)
        .await
        .unwrap());
    assert_eq!(
        store.tx_transition_pool_status(&remove).await.unwrap(),
        TransitionOutcome::Superseded,
    );
    assert_eq!(
        store.mutation_permit(pool).await.unwrap(),
        Some(permit.clone())
    );

    assert!(store
        .settle_mutation(pool, &permit.permit_id)
        .await
        .unwrap());
    assert_eq!(
        store.tx_transition_pool_status(&remove).await.unwrap(),
        TransitionOutcome::Applied,
    );
    assert_eq!(
        store
            .admit_mutation(pool, lease, &competing, 1, now)
            .await
            .unwrap(),
        PermitAdmission::Refused,
    );
    assert_eq!(store.mutation_permit(pool).await.unwrap(), None);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lane_bootstrap_staging_preemption_promotion_and_expiry_work_atomically() {
    let (db, store) = open_migrated_test_db("wp2_lane_lifecycle").await;
    let now = now_ms();

    // Bootstrap seeding is idempotent and inserts both agent and machine with status="active".
    let seeded_a = store
        .bootstrap_seed_lane_releases(
            Some("example.invalid/agent:v1"),
            Some("example.invalid/machine:v1"),
            now,
        )
        .await
        .unwrap();
    let seeded_b = store
        .bootstrap_seed_lane_releases(
            Some("example.invalid/agent:v999"),
            Some("example.invalid/machine:v999"),
            now + 10,
        )
        .await
        .unwrap();
    assert_eq!(seeded_a.len(), 2);
    assert_eq!(
        seeded_b[0].release.active_image.as_deref(),
        Some("example.invalid/agent:v1")
    );
    assert_eq!(
        store.list_owned_lane_releases(&[900, 157]).await.unwrap(),
        seeded_a,
    );
    assert_eq!(
        store.list_owned_lane_releases(&[900]).await.unwrap(),
        vec![seeded_a[1].clone()],
    );
    assert!(store.list_owned_lane_releases(&[42]).await.unwrap().is_empty());
    assert!(store.list_owned_lane_releases(&[]).await.unwrap().is_empty());

    // Stage candidate v1, then preempt with candidate v2 -> v1 immediately moves to Draining.
    let s1 = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v1".into(),
            target_image: "example.invalid/agent:v1".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            configuration: None,
            op_id: "stage:v1".into(),
            owner_member: "member-a".into(),
            now_ms: now + 20,
        })
        .await
        .unwrap();
    assert_eq!(s1.preempted_pool_id, None);
    assert_eq!(s1.candidate_target.target.release_seq, 1);

    let s2 = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v2".into(),
            target_image: "example.invalid/agent:v2".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 3,
            configuration: None,
            op_id: "stage:v2".into(),
            owner_member: "member-a".into(),
            now_ms: now + 30,
        })
        .await
        .unwrap();
    assert_eq!(s2.preempted_pool_id.as_deref(), Some("pool-v1"));
    assert_eq!(s2.candidate_target.target.release_seq, 2);
    let old_v1 = store.get_target("pool-v1").await.unwrap().unwrap();
    assert_eq!(old_v1.target.status, WarmPoolStatus::Draining);
    assert_eq!(old_v1.target.target_replicas, 0);

    // Promote v2 atomically to active default (simulating a surviving replica takeover).
    let staged_lease = s2.lane.release.op_lease.as_ref().unwrap();
    let lane_fence = staged_lease.op_fence;
    let promoted = store
        .tx_promote_lane_candidate(&PromoteLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_lane_fence: Some(lane_fence),
            candidate_pool_id: "pool-v2".into(),
            candidate_release_seq: 2,
            owner_member: "member-b".into(),
            cooldown_ms: DEFAULT_SUPERSEDED_COOLDOWN_MS,
            now_ms: now + 40,
        })
        .await
        .unwrap();
    assert_eq!(promoted.promoted_pool_id, "pool-v2");
    assert_eq!(promoted.lane.release.release_seq, 2);
    assert_eq!(promoted.op_id.as_deref(), Some(staged_lease.op_id.as_str()));
    assert_eq!(promoted.op_fence, Some(lane_fence + 1));
    let promoted_lease = promoted.lane.release.op_lease.as_ref().unwrap();
    assert_eq!(promoted_lease.op_id, staged_lease.op_id);
    assert_eq!(promoted_lease.owner_member, "member-b");
    assert_eq!(promoted_lease.op_fence, lane_fence + 1);
    assert_eq!(promoted_lease.originating_fence(), lane_fence);
    assert_eq!(
        promoted_lease.lease_until_ms,
        now + 40
            + i64::try_from(layer2_core::warm_pool::PoolOpLease::LEASE_DURATION.as_millis())
                .unwrap()
    );
    assert_eq!(
        promoted_lease.deadline_at_ms,
        now + 40 + i64::try_from(PoolOpKind::PromoteCandidate.hard_deadline().as_millis()).unwrap()
    );
    assert_eq!(
        promoted.lane.release.active_default_pool_id.as_deref(),
        Some("pool-v2")
    );
    let active = store.get_target("pool-v2").await.unwrap().unwrap().target;
    assert_eq!(active.status, WarmPoolStatus::Active);
    let mut activation = db.client().start_session().await.unwrap();
    activation.start_transaction().await.unwrap();
    assert!(matches!(
        store
            .fence_activation(&mut activation, &active, Some(false))
            .await,
        Err(WarmPoolV2StoreError::Superseded)
    ));
    store
        .fence_activation(&mut activation, &active, Some(true))
        .await
        .unwrap();
    activation.abort_transaction().await.unwrap();

    // Stage v3 and let its 900s prewarm deadline expire -> abort clears candidate & drains pool-v3.
    let s3 = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v3".into(),
            target_image: "example.invalid/agent:v3".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            configuration: None,
            op_id: "stage:v3".into(),
            owner_member: "member-a".into(),
            now_ms: now + 50,
        })
        .await
        .unwrap();
    let s3_fence = s3.lane.release.op_lease.as_ref().unwrap().op_fence;
    assert!(!store
        .tx_abort_expired_candidate(WarmPoolLane::Agent, s3_fence, "pool-v3", now + 60)
        .await
        .unwrap());
    assert!(store
        .tx_abort_expired_candidate(
            WarmPoolLane::Agent,
            s3_fence,
            "pool-v3",
            now + 50 + CANDIDATE_PREWARM_DEADLINE_MS,
        )
        .await
        .unwrap());
    assert!(store
        .get_lane_release(WarmPoolLane::Agent)
        .await
        .unwrap()
        .unwrap()
        .release
        .candidate
        .is_none());
    assert_eq!(
        store
            .get_target("pool-v3")
            .await
            .unwrap()
            .unwrap()
            .target
            .status,
        WarmPoolStatus::Draining
    );

    let staged_at = now + 51 + CANDIDATE_PREWARM_DEADLINE_MS;
    let staged = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v4".into(),
            target_image: "example.invalid/agent:v4".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 4,
            configuration: None,
            op_id: "stage:v4".into(),
            owner_member: "member-a".into(),
            now_ms: staged_at,
        })
        .await
        .unwrap();
    let same_owner_fence = staged.lane.release.op_lease.as_ref().unwrap().op_fence;
    let cutover_at = staged_at + 1;
    let cutover = store
        .tx_promote_lane_candidate_with_hint(
            &PromoteLaneCandidateInput {
                lane: WarmPoolLane::Agent,
                expected_lane_fence: Some(same_owner_fence),
                candidate_pool_id: "pool-v4".into(),
                candidate_release_seq: staged.candidate_target.target.release_seq,
                owner_member: "member-a".into(),
                cooldown_ms: DEFAULT_SUPERSEDED_COOLDOWN_MS,
                now_ms: cutover_at,
            },
            Some(&staged.lane),
        )
        .await
        .unwrap();
    assert_eq!(cutover.op_fence, Some(same_owner_fence));
    assert_eq!(cutover.superseded_pool_id.as_deref(), Some("pool-v2"));
    assert_eq!(
        cutover.lane.release.active_default_pool_id.as_deref(),
        Some("pool-v4")
    );
    assert_eq!(
        store
            .get_target("pool-v4")
            .await
            .unwrap()
            .unwrap()
            .target
            .status,
        WarmPoolStatus::Active
    );
    let old = store.get_target("pool-v2").await.unwrap().unwrap().target;
    assert_eq!(old.status, WarmPoolStatus::Draining);
    assert_eq!(old.target_replicas, 0);
    assert_eq!(
        old.retire_eligible_after_ms,
        Some(cutover_at + DEFAULT_SUPERSEDED_COOLDOWN_MS)
    );

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_candidate_is_withdrawn_only_at_its_own_release_sequence() {
    let (db, store) = open_migrated_test_db("wp2_candidate_withdrawal").await;
    let now = now_ms();
    store
        .bootstrap_seed_lane_releases(
            Some("example.invalid/agent:v1"),
            Some("example.invalid/machine:v1"),
            now,
        )
        .await
        .unwrap();
    let staged = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-w1".into(),
            target_image: "example.invalid/agent:w1".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            configuration: None,
            op_id: "stage:w1".into(),
            owner_member: "member-a".into(),
            now_ms: now + 10,
        })
        .await
        .unwrap();
    let release_seq = staged.lane.release.release_seq;
    let before = store.get_target("pool-w1").await.unwrap().unwrap();

    // Another release sequence, another pool and an empty name leave the candidate alone.
    for (seq, pool_id) in [(release_seq + 1, "pool-w1"), (release_seq, "pool-w2")] {
        assert!(!store
            .tx_abort_lane_candidate(WarmPoolLane::Agent, seq, pool_id, now + 20)
            .await
            .unwrap());
    }
    assert!(matches!(
        store
            .tx_abort_lane_candidate(WarmPoolLane::Agent, release_seq, "", now + 20)
            .await,
        Err(WarmPoolV2StoreError::Invalid("candidate_pool_id"))
    ));
    let kept = store
        .get_lane_release(WarmPoolLane::Agent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        kept.release.candidate.as_ref().map(|c| c.pool_id.as_str()),
        Some("pool-w1")
    );
    let unchanged = store.get_target("pool-w1").await.unwrap().unwrap();
    assert_eq!(unchanged.revision, before.revision);
    assert_eq!(unchanged.target.status, before.target.status);

    // Its own sequence withdraws it before its deadline and starts draining its pool once.
    for expected in [true, false] {
        assert_eq!(
            store
                .tx_abort_lane_candidate(WarmPoolLane::Agent, release_seq, "pool-w1", now + 30)
                .await
                .unwrap(),
            expected
        );
    }
    let lane = store
        .get_lane_release(WarmPoolLane::Agent)
        .await
        .unwrap()
        .unwrap();
    assert!(lane.release.candidate.is_none());
    let drained = store.get_target("pool-w1").await.unwrap().unwrap();
    assert_eq!(drained.target.status, WarmPoolStatus::Draining);
    assert_eq!(drained.target.target_replicas, 0);
    assert!(drained.target.op_lease.is_none());
    assert_eq!(drained.revision, before.revision + 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn admin_idempotency_reuses_operation_claims_for_three_state_lifecycle() {
    let (db, store) = open_migrated_test_db("wp2_admin_idempotency").await;
    let now = now_ms();
    store
        .bootstrap_seed_lane_releases(Some("example.invalid/agent:v1"), None, now)
        .await
        .unwrap();

    let config = crate::warm_pools_v2::test_pool_configuration("example.invalid/agent:v1");
    let id = config.config_sha256.as_str();
    let req = AdminPoolWriteRequest {
        subject: "admin:alice".into(),
        route: "PUT /admin/warm-pools/custom-1".into(),
        idempotency_key: Some("idem-key-1".into()),
        payload_digest_override: None,
        pool_id: id.into(),
        op_id: "admin-op-1".into(),
        owner_member: "member-a".into(),
        kind: AdminPoolWriteKind::Create {
            image: "example.invalid/agent:v1".into(),
            lane: WarmPoolLane::Agent,
            target_replicas: 4,
            isolation_profile_sha256: profile_sha256(),
        },
        expected_revision: None,
        configuration: Some(config.clone()),
        now_ms: now,
    };

    // 1. Fresh admit -> Accepted { is_replay: false }, stored in operation_claims
    // without installing a foreign HTTP-pod op_lease.
    let first = store.tx_admin_admit_pool_op(&req, &|_| None).await.unwrap();
    match first {
        AdminAdmitOutcome::Accepted {
            target, is_replay, ..
        } => {
            assert!(!is_replay);
            assert_eq!(target.target.target_replicas, 4);
            assert_eq!(target.target.op_lease, None);
            assert!(target.reconcile_requested);
        }
        other => panic!("expected fresh Accepted, got {other:?}"),
    }
    assert_eq!(
        db.collection::<Document>("operation_claims")
            .count_documents(doc! { "pool_id": id })
            .await
            .unwrap(),
        1
    );

    // 2. Identical replay before settlement -> Accepted { is_replay: true } (202).
    let replay = store.tx_admin_admit_pool_op(&req, &|_| None).await.unwrap();
    assert!(matches!(
        replay,
        AdminAdmitOutcome::Accepted {
            is_replay: true,
            ..
        }
    ));

    // 3. Same key with mutated payload -> PayloadMismatch (422).
    let mut conflicting = req.clone();
    conflicting.kind = AdminPoolWriteKind::Create {
        image: "example.invalid/agent:v1".into(),
        lane: WarmPoolLane::Agent,
        target_replicas: 9,
        isolation_profile_sha256: profile_sha256(),
    };
    assert_eq!(
        store
            .tx_admin_admit_pool_op(&conflicting, &|_| None)
            .await
            .unwrap(),
        AdminAdmitOutcome::PayloadMismatch
    );

    // 4. A different shard-owning member acquires immediately at `now` (0ms stall)
    // and settles operation_claims atomically -> next replay returns SettledReplay (200).
    let target_fence = match store
        .tx_reacquire_or_takeover_pool_op(id, "admin-op-1", PoolOpKind::ResizePool, "member-b", now)
        .await
        .unwrap()
    {
        OpLeaseTakeoverOutcome::Acquired { lease } => lease.op_fence,
        other => panic!("expected immediate Acquired for foreign shard owner, got {other:?}"),
    };
    let obs = store
        .tx_record_reconcile_observation(
            id,
            target_fence,
            WarmPoolStatus::Preparing,
            &ReconcileObservation {
                observed_ready_replicas: 4,
                observed_spec_replicas: 4,
                binding: None,
                last_error: None,
                clear_op_lease_on_success: true,
                settle_admin_op: Some(AdminOpSettlementKey {
                    subject: req.subject.clone(),
                    route: req.route.clone(),
                    idempotency_key: req.idempotency_key.clone().unwrap(),
                    status_code: 200,
                }),
                now_ms: now + 100,
            },
        )
        .await
        .unwrap();
    assert_eq!(obs, TransitionOutcome::Applied);

    let settled = store.tx_admin_admit_pool_op(&req, &|_| None).await.unwrap();
    match settled {
        AdminAdmitOutcome::SettledReplay { outcome, .. } => {
            assert_eq!(outcome.status_code, 200);
            assert_eq!(outcome.pool_id, id);
            assert_eq!(outcome.target_replicas, 4);
        }
        other => panic!("expected SettledReplay, got {other:?}"),
    }

    let claims = db.collection::<Document>("operation_claims");
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    for (suffix, kind) in [
        ("resize", AdminPoolWriteKind::Resize { target_replicas: 5 }),
        ("reconcile", AdminPoolWriteKind::Reconcile),
    ] {
        let keyed = AdminPoolWriteRequest {
            idempotency_key: Some(format!("idem-{suffix}")),
            op_id: format!("admin-{suffix}"),
            kind,
            now_ms: now + 150,
            ..req.clone()
        };
        assert!(matches!(
            store.tx_admin_admit_pool_op(&keyed, &|_| None).await.unwrap(),
            AdminAdmitOutcome::Accepted { is_replay: false, .. }
        ));
        let receipt = claims
            .find_one(doc! {"claim_id": &keyed.op_id})
            .await
            .unwrap()
            .unwrap();
        assert!(!receipt.contains_key("selected_target"));
        assert!(!receipt.contains_key("disabled_pool"));
        let observed = format!("observed-after-{suffix}");
        let updated = targets
            .update_one(doc! {"_id": id}, doc! {"$set": {"last_error": &observed}})
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1);
        assert!(matches!(
            store.tx_admin_admit_pool_op(&keyed, &|_| None).await.unwrap(),
            AdminAdmitOutcome::Accepted { target, is_replay: true, disabled_pool: None }
                if target.last_error.as_deref() == Some(observed.as_str())
        ));
    }
    assert!(matches!(
        store.tx_admin_admit_pool_op(&req, &|_| None).await.unwrap(),
        AdminAdmitOutcome::SettledReplay { target, .. }
            if target.target.target_replicas == 4 && target.last_error.is_none()
    ));

    // 5. Cold target ensure + takeover + retirement tombstone excludes it from non-retired shard scans.
    let cold = store
        .tx_ensure_on_demand_cold_target(&EnsureColdTargetInput {
            pool_id: "cold-agent-1".into(),
            lane: WarmPoolLane::Agent,
            image: "example.invalid/cold:v1".into(),
            isolation_profile_sha256: profile_sha256(),
            configuration: None,
            idle_ttl_ms: Some(300_000),
            op_id: "cold-op-1".into(),
            owner_member: "member-a".into(),
            now_ms: now + 200,
        })
        .await
        .unwrap();
    let cold_shard = cold.target.shard_id;
    let taken = store
        .tx_reacquire_or_takeover_pool_op(
            "cold-agent-1",
            "cold-op-1",
            PoolOpKind::EnsureColdPool,
            "member-b",
            now + 10_000,
        )
        .await
        .unwrap();
    let new_fence = match taken {
        OpLeaseTakeoverOutcome::Acquired { lease } => {
            assert_eq!(lease.op_fence, 2);
            assert_eq!(lease.originating_fence(), 1);
            lease.op_fence
        }
        other => panic!("expected Acquired takeover, got {other:?}"),
    };
    for (from, to) in [
        (WarmPoolStatus::Preparing, WarmPoolStatus::Draining),
        (WarmPoolStatus::Draining, WarmPoolStatus::Removing),
        (WarmPoolStatus::Removing, WarmPoolStatus::Retired),
    ] {
        assert_eq!(
            store
                .tx_transition_pool_status(&PoolStatusTransitionInput {
                    expected_selected: None,
                    pool_id: "cold-agent-1".into(),
                    expected_revision: store
                        .get_target("cold-agent-1")
                        .await
                        .unwrap()
                        .unwrap()
                        .revision,
                    expected_fence: Some(new_fence),
                    from,
                    to,
                    retire_eligible_after_ms: None,
                    now_ms: now + 11_000,
                })
                .await
                .unwrap(),
            TransitionOutcome::Applied
        );
    }
    assert!(store
        .list_owned_non_retired_targets(&[cold_shard])
        .await
        .unwrap()
        .iter()
        .all(|row| row.target.pool_id != "cold-agent-1"));

    let (targets, lanes) = store.admin_inventory().await.unwrap();
    assert_eq!(lanes.len(), 2);
    for lane in [WarmPoolLane::Agent, WarmPoolLane::Machine] {
        assert!(lanes.iter().any(|row| row.release.lane == lane));
    }
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].target.pool_id, id);

    // Retired tombstones never revive.
    let revive = store
        .tx_ensure_on_demand_cold_target(&EnsureColdTargetInput {
            pool_id: "cold-agent-1".into(),
            lane: WarmPoolLane::Agent,
            image: "example.invalid/cold:v1".into(),
            isolation_profile_sha256: profile_sha256(),
            configuration: None,
            idle_ttl_ms: None,
            op_id: "cold-op-2".into(),
            owner_member: "member-b".into(),
            now_ms: now + 12_000,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        revive,
        WarmPoolV2StoreError::NotWritable {
            status: WarmPoolStatus::Retired
        }
    ));

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_resize_successor_clears_its_predecessors_reconcile_failure_in_the_same_cas() {
    use crate::store::{
        sandbox_mongo::start_transaction,
        warm_pools_v2::lease_ops::clear_pool_lease_and_advance_fence,
    };
    use cma_am_mongo_primitives::guarded::PreemptionOutcome;
    use cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2;

    let (db, store) = open_migrated_test_db("wp2_admin_resize_successor").await;
    let now = now_ms();
    store
        .bootstrap_seed_lane_releases(Some("example.invalid/agent:v1"), None, now)
        .await
        .unwrap();
    let config = crate::warm_pools_v2::test_pool_configuration("example.invalid/agent:v1");
    let id = config.config_sha256.as_str();
    let write = |key: &str,
                 op_id: &str,
                 kind: AdminPoolWriteKind,
                 expected_revision: Option<u64>| AdminPoolWriteRequest {
        subject: "admin:alice".into(),
        route: "PUT /admin/warm-pools/custom-resize".into(),
        idempotency_key: Some(key.into()),
        payload_digest_override: None,
        pool_id: id.into(),
        op_id: op_id.into(),
        owner_member: "member-a".into(),
        kind,
        expected_revision,
        configuration: Some(config.clone()),
        now_ms: now,
    };
    let failed = |at: i64| ReconcileObservation {
        observed_ready_replicas: 0,
        observed_spec_replicas: 0,
        binding: None,
        last_error: Some("quota".into()),
        clear_op_lease_on_success: true,
        settle_admin_op: None,
        now_ms: at,
    };
    let accepted = |outcome: AdminAdmitOutcome| match outcome {
        AdminAdmitOutcome::Accepted { target, .. } => target,
        other => panic!("expected Accepted, got {other:?}"),
    };

    let created = accepted(
        store
            .tx_admin_admit_pool_op(
                &write(
                    "resize-create",
                    "admin-resize-1",
                    AdminPoolWriteKind::Create {
                        image: "example.invalid/agent:v1".into(),
                        lane: WarmPoolLane::Agent,
                        target_replicas: 4,
                        isolation_profile_sha256: profile_sha256(),
                    },
                    None,
                ),
                &|_| None,
            )
            .await
            .unwrap(),
    );
    assert_eq!(created.target.op_lease, None);
    let predecessor = match store
        .tx_reacquire_or_takeover_pool_op(
            id,
            "admin-resize-1",
            PoolOpKind::ResizePool,
            "member-b",
            now,
        )
        .await
        .unwrap()
    {
        OpLeaseTakeoverOutcome::Acquired { lease } => lease.op_fence,
        other => panic!("expected Acquired predecessor lease, got {other:?}"),
    };
    assert_eq!(
        store
            .tx_record_reconcile_observation(
                id,
                predecessor,
                WarmPoolStatus::Preparing,
                &failed(now + 100),
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let failing = store.get_target(id).await.unwrap().unwrap();
    assert_eq!(failing.last_error.as_deref(), Some("quota"));

    // Disable: the successor's own CAS clears the superseded failure and advances
    // last_op_fence without installing a foreign HTTP-pod op_lease.
    let disabled = accepted(
        store
            .tx_admin_admit_pool_op(
                &write(
                    "resize-disable",
                    "admin-resize-2",
                    AdminPoolWriteKind::Resize { target_replicas: 0 },
                    Some(failing.revision),
                ),
                &|_| None,
            )
            .await
            .unwrap(),
    );
    assert_eq!(disabled.last_error, None);
    assert_eq!(disabled.target.target_replicas, 0);
    assert_eq!(disabled.revision, failing.revision + 1);
    assert_eq!(disabled.configuration, failing.configuration);
    assert_eq!(disabled.target.op_lease, None);
    assert!(disabled.last_op_fence > predecessor);
    assert_eq!(
        disabled.last_op_fence,
        failing.last_op_fence.max(predecessor) + 1
    );

    // A late failure from the superseded fence cannot restore it.
    assert_ne!(
        store
            .tx_record_reconcile_observation(
                id,
                predecessor,
                WarmPoolStatus::Preparing,
                &failed(now + 200),
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let after_stale = store.get_target(id).await.unwrap().unwrap();
    assert_eq!(after_stale.last_error, None);

    // Enable keeps the failure cleared until the shard owner's successor fence records one.
    let enabled = accepted(
        store
            .tx_admin_admit_pool_op(
                &write(
                    "resize-enable",
                    "admin-resize-3",
                    AdminPoolWriteKind::Resize { target_replicas: 3 },
                    Some(after_stale.revision),
                ),
                &|_| None,
            )
            .await
            .unwrap(),
    );
    assert_eq!(enabled.last_error, None);
    assert_eq!(enabled.target.target_replicas, 3);
    assert_eq!(enabled.target.op_lease, None);
    assert_eq!(after_stale.target.op_lease, None);
    assert_eq!(enabled.last_op_fence, after_stale.last_op_fence + 1);
    assert_eq!(enabled.revision, after_stale.revision + 1);
    let current = match store
        .tx_reacquire_or_takeover_pool_op(
            id,
            "admin-resize-3",
            PoolOpKind::ResizePool,
            "member-b",
            now + 250,
        )
        .await
        .unwrap()
    {
        OpLeaseTakeoverOutcome::Acquired { lease } => lease.op_fence,
        other => panic!("expected Acquired successor lease, got {other:?}"),
    };
    assert!(current > disabled.last_op_fence);
    assert_eq!(current, enabled.last_op_fence + 1);
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let live = store.get_target(id).await.unwrap().unwrap();
    let mut stale = live.clone();
    stale.target.op_lease.as_mut().unwrap().op_fence = predecessor;
    let mut status_miss = live.clone();
    status_miss.target.status = WarmPoolStatus::Removing;

    let mut session = targets.client().start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    for (observed, expected) in [
        (&stale, PreemptionOutcome::StaleFence),
        (&status_miss, PreemptionOutcome::Superseded),
        (&enabled, PreemptionOutcome::Superseded),
    ] {
        assert_eq!(
            clear_pool_lease_and_advance_fence(&targets, &mut session, observed, doc! {}, true)
                .await
                .unwrap(),
            expected,
        );
    }
    session.abort_transaction().await.unwrap();
    assert_eq!(
        store
            .tx_record_reconcile_observation(
                id,
                current,
                WarmPoolStatus::Preparing,
                &failed(now + 300),
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let unavailable = store.get_target(id).await.unwrap().unwrap();
    assert_eq!(unavailable.last_error.as_deref(), Some("quota"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_size_of_an_operator_stays_when_the_default_is_retargeted() {
    let (db, store) = open_migrated_test_db("wp2_lane_retarget").await;
    let now = now_ms();
    store
        .bootstrap_seed_lane_releases(Some("example.invalid/agent:v1"), Some("  "), now)
        .await
        .unwrap();
    let blank = store.get_lane_release(WarmPoolLane::Machine).await.unwrap();
    assert_eq!(blank.unwrap().release.active_image, None);
    store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v1".into(),
            target_image: "example.invalid/agent:v1".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            configuration: None,
            op_id: "stage:v1".into(),
            owner_member: "member-a".into(),
            now_ms: now,
        })
        .await
        .unwrap();
    let lanes = db.collection::<Document>(LANE_RELEASES);
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let size = || async {
        store
            .get_target("pool-v1")
            .await
            .unwrap()
            .unwrap()
            .target
            .target_replicas
    };
    let retarget = |pool: &'static str, replicas| {
        store.tx_retarget_lane_default(WarmPoolLane::Agent, pool, replicas, now + 1)
    };
    // The pool is not the default of its lane yet.
    assert!(!retarget("pool-v1", 4).await.unwrap());
    lanes
        .update_one(
            doc! {"_id": "agent"},
            doc! {"$set": {"active_default_pool_id": "pool-v1"}},
        )
        .await
        .unwrap();
    // It is the default, but still preparing.
    assert!(!retarget("pool-v1", 4).await.unwrap());
    targets
        .update_one(doc! {"_id": "pool-v1"}, doc! {"$set": {"status": "active"}})
        .await
        .unwrap();
    assert!(retarget("pool-v1", 4).await.unwrap());
    assert!(!retarget("pool-v2", 5).await.unwrap());
    assert_eq!(size().await, 4);
    for (operator, replicas, written, expected) in [
        (3_i64, 5, false, 4),
        (3, 2, false, 4),
        (3, 3, true, 3),
        (0, 3, false, 3),
        (0, 0, true, 0),
    ] {
        lanes
            .update_one(
                doc! {"_id": "agent"},
                doc! {"$set": {"active_operator_replicas": operator}},
            )
            .await
            .unwrap();
        assert_eq!(retarget("pool-v1", replicas).await.unwrap(), written);
        assert_eq!(size().await, expected, "{operator} {replicas}");
    }
    assert!(retarget("", 0).await.is_err());
    assert!(retarget("pool-v1", MAX_TARGET_REPLICAS + 1).await.is_err());
    db.drop().await.unwrap();
}
