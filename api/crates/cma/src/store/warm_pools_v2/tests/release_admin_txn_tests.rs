//! Live-MongoDB 8.0.13 tests for lane releases, candidate preemption/cutover, cold ensure, and admin idempotency.

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::warm_pool::{
    PoolOpKind, WarmPoolLane, WarmPoolStatus, CANDIDATE_PREWARM_DEADLINE_MS,
    DEFAULT_SUPERSEDED_COOLDOWN_MS,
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

    // Stage candidate v1, then preempt with candidate v2 -> v1 immediately moves to Draining.
    store
        .seed_prepared_slots(WarmPoolLane::Agent, 2)
        .await
        .unwrap();
    assert_eq!(
        db.collection::<Document>(cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0,
        "seeding an unselected lane must not create a pool"
    );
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
    let targets =
        db.collection::<Document>(cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2);
    targets
        .update_one(
            doc! {"_id":"pool-v2"},
            doc! {"$unset":{"prepared_slots":""}},
        )
        .await
        .unwrap();
    store
        .seed_prepared_slots(WarmPoolLane::Agent, 2)
        .await
        .unwrap();
    store
        .seed_prepared_slots(WarmPoolLane::Agent, 0)
        .await
        .unwrap();
    store
        .seed_prepared_slots(WarmPoolLane::Machine, 1)
        .await
        .unwrap();
    assert_eq!(
        store
            .get_target("pool-v2")
            .await
            .unwrap()
            .unwrap()
            .prepared_slots,
        Some(2),
        "a later replica must preserve the seeded count"
    );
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
    assert_eq!(
        store
            .get_target("pool-v2")
            .await
            .unwrap()
            .unwrap()
            .target
            .status,
        WarmPoolStatus::Active
    );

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
    assert_eq!(
        s3.candidate_target.prepared_slots,
        Some(2),
        "a staged successor must inherit its serving pool count"
    );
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

    let next = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-v4".into(),
            target_image: "example.invalid/agent:v4".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            configuration: None,
            op_id: "stage:v4".into(),
            owner_member: "member-a".into(),
            now_ms: now + CANDIDATE_PREWARM_DEADLINE_MS + 100,
        })
        .await
        .unwrap();
    let promoted = store
        .tx_promote_lane_candidate_with_hint(
            &PromoteLaneCandidateInput {
                lane: WarmPoolLane::Agent,
                expected_lane_fence: next.lane.release.op_lease.as_ref().map(|l| l.op_fence),
                candidate_pool_id: "pool-v4".into(),
                candidate_release_seq: next.candidate_target.target.release_seq,
                owner_member: "member-a".into(),
                cooldown_ms: DEFAULT_SUPERSEDED_COOLDOWN_MS,
                now_ms: now + CANDIDATE_PREWARM_DEADLINE_MS + 110,
            },
            Some(&next.lane),
        )
        .await
        .unwrap();
    let id = promoted.promoted_pool_id.as_str();
    assert_eq!(
        store.get_target(id).await.unwrap().unwrap().prepared_slots,
        Some(2),
        "an image promotion must inherit the selected count"
    );
    targets
        .update_one(doc! {"_id":id}, doc! {"$set":{"prepared_slots":0_i64}})
        .await
        .unwrap();
    store
        .seed_prepared_slots(WarmPoolLane::Agent, 2)
        .await
        .unwrap();
    assert_eq!(
        store.get_target(id).await.unwrap().unwrap().prepared_slots,
        Some(0),
        "an operator's explicit zero must survive startup"
    );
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

    let mut config = crate::warm_pools_v2::test_pool_configuration("example.invalid/agent:v1");
    config.spec.home.mode = layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2;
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
            prepared_slots: Some(2),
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
            assert_eq!(
                target.prepared_slots,
                Some(2),
                "Configure must persist the selected pool's prepared count"
            );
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
        prepared_slots: None,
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

    let mut different_slots = req.clone();
    if let AdminPoolWriteKind::Create { prepared_slots, .. } = &mut different_slots.kind {
        *prepared_slots = Some(0);
    }
    assert_eq!(
        store
            .tx_admin_admit_pool_op(&different_slots, &|_| None)
            .await
            .unwrap(),
        AdminAdmitOutcome::PayloadMismatch
    );
    let activity = db.collection::<Document>("activity");
    assert_eq!(activity.count_documents(doc!{"record.action":"configure", "record.detail.setting":"target_replicas=4,prepared_slots=2"}).await.unwrap(),1,"replay must preserve the original count and emit only one Configure audit");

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
    let (_db, store) = open_migrated_test_db("wp2_admin_resize_successor").await;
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
                        prepared_slots: None,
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
