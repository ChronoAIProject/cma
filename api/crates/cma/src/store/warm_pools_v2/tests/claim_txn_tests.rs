//! Live-MongoDB tests for claim guards, adoption, allocation fences, and cleanup races.

use std::sync::Arc;

use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{
    warm_pool::{
        pool_shard_id, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
        WarmPoolTransitionError,
    },
    OutboxStatus, SandboxId, SubjectId,
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    insert_provisioning_sandbox, now_ms, open_migrated_test_db, profile_sha256,
    synthetic_detached_authority, synthetic_op_ctx,
};
use crate::store::{
    outbox_debts::{ClaimOutcome, GuardOutcome, WriteDisposition},
    warm_pools_v2::{
        documents::encode_target, Op1BClaimGuardInput, PoolStatusTransitionInput,
        PreparedRefillGuardInput, PromoteLaneCandidateInput, StageLaneCandidateInput,
        WarmPoolTargetDoc, WarmPoolV2Store as _, WarmPoolV2StoreError,
    },
};

async fn seed_active_pool(
    db: &mongodb::Database,
    pool_id: &str,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    now: i64,
) {
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: pool_id.to_owned(),
            shard_id: pool_shard_id(pool_id),
            lane_machine: false,
            mode,
            status,
            isolation_profile_sha256: profile_sha256(),
            target_replicas: if mode == WarmPoolMode::OnDemandCold {
                0
            } else {
                2
            },
            operator_replicas: None,
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: now,
            idle_ttl_ms: None,
            op_lease: Some(
                layer2_core::warm_pool::PoolOpLease::successor(
                    None,
                    format!("seed:{pool_id}"),
                    layer2_core::warm_pool::PoolOpKind::PrepareCandidate,
                    "member-a".into(),
                    now,
                )
                .unwrap(),
            ),
        },
        image: "example.invalid/runtime:v1".into(),
        configuration: None,
        binding: None,
        revision: 1,
        last_op_fence: 1,
        reconcile_requested: false,
        pending_admin_settlement: None,
        observed_ready_replicas: 2,
        observed_spec_replicas: 2,
        last_reconciled_at_ms: Some(now),
        last_error: None,
        created_at_ms: now,
        updated_at_ms: now,
    };
    db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .insert_one(encode_target(&row).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn tx_claim_guard_replay_and_adoption_preserve_exact_i64_active_claims() {
    let (db, store) = open_migrated_test_db("wp2_claim_adopt").await;
    let now = now_ms();
    seed_active_pool(
        &db,
        "pool-a",
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        now,
    )
    .await;

    let ctx = synthetic_op_ctx(
        "sbx-claim-1",
        "create:sbx-claim-1",
        "member-a",
        now,
        now + 60_000,
    );
    insert_provisioning_sandbox(&db, &ctx, "acct:alice").await;

    let input = Op1BClaimGuardInput {
        ctx: ctx.clone(),
        owner_id: SubjectId::new("acct:alice"),
        pool_id: "pool-a".into(),
        allow_cold_fallback_activation: false,
        now_ms: now,
    };
    let first = store.tx_select_pool_and_guard_claim(&input).await.unwrap();
    assert!(!first.replayed);
    assert!(!first.promoted_from_preparing);

    // Replay under identical claim_key must NOT double-increment active_claims.
    let replay = store.tx_select_pool_and_guard_claim(&input).await.unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.claim_key, first.claim_key);
    assert_eq!(replay.debt_key, first.debt_key);

    let raw_target = db
        .collection::<Document>(WARM_POOL_TARGETS_V2)
        .find_one(doc! { "_id": "pool-a" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw_target.get("active_claims"), Some(&Bson::Int64(1)));
    assert_eq!(
        db.collection::<Document>(POOL_CLAIM_LEASES)
            .count_documents(doc! { "_id": &first.claim_key })
            .await
            .unwrap(),
        1
    );
    let guard_row = db
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! { "_id": &first.debt_key })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(guard_row.get_str("status").unwrap(), "guard_pending");
    assert_eq!(guard_row.get_str("kind").unwrap(), "pool_claim_cleanup");

    // Invariant I2: cannot move to Removing while active_claims == 1 (Rust + Mongo validator).
    let draining = store
        .tx_transition_pool_status(&PoolStatusTransitionInput {
            pool_id: "pool-a".into(),
            expected_fence: Some(1),
            from: WarmPoolStatus::Active,
            to: WarmPoolStatus::Draining,
            retire_eligible_after_ms: Some(now),
            now_ms: now + 1,
        })
        .await
        .unwrap();
    assert_eq!(
        draining,
        cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
    );
    let err = store
        .tx_transition_pool_status(&PoolStatusTransitionInput {
            pool_id: "pool-a".into(),
            expected_fence: Some(1),
            from: WarmPoolStatus::Draining,
            to: WarmPoolStatus::Removing,
            retire_eligible_after_ms: None,
            now_ms: now + 2,
        })
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        WarmPoolV2StoreError::Transition(WarmPoolTransitionError::ActiveClaimsRemaining {
            active_claims: 1,
            ..
        })
    ));

    // Txn-2 adoption atomically removes lease, decrements active_claims to 0, settles guard.
    let authority = synthetic_detached_authority(
        "sbx-claim-1",
        "pool-a",
        &first.claim_name,
        "example.invalid/runtime:v1",
    );
    let decremented = store
        .tx_commit_adoption_and_detach(&first.claim_key, &first.debt_key, &ctx, &authority, now + 5)
        .await
        .unwrap();
    assert_eq!(decremented.as_deref(), Some("pool-a"));
    assert_eq!(
        store
            .get_target("pool-a")
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );
    assert_eq!(
        db.collection::<Document>(POOL_CLAIM_LEASES)
            .count_documents(doc! { "_id": &first.claim_key })
            .await
            .unwrap(),
        0
    );
    let settled_guard = db
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! { "_id": &first.debt_key })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled_guard.get_str("status").unwrap(), "settled");

    // Replaying Txn-2 is a safe no-op and never underflows active_claims.
    let replayed_adopt = store
        .tx_commit_adoption_and_detach(&first.claim_key, &first.debt_key, &ctx, &authority, now + 6)
        .await
        .unwrap();
    assert_eq!(replayed_adopt, None);
    assert_eq!(
        store
            .get_target("pool-a")
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn tx_claim_guard_rejects_stale_fence_and_expired_server_deadline() {
    let (db, store) = open_migrated_test_db("wp2_b2_fence").await;
    let now = now_ms();
    seed_active_pool(
        &db,
        "pool-b",
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        now,
    )
    .await;

    // Expired deadline ($$NOW > deadline_at_ms) must fail closed.
    let expired_ctx = synthetic_op_ctx(
        "sbx-expired",
        "create:sbx-expired",
        "member-a",
        now - 20_000,
        now - 1_000,
    );
    insert_provisioning_sandbox(&db, &expired_ctx, "acct:bob").await;
    let err = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx: expired_ctx,
            owner_id: SubjectId::new("acct:bob"),
            pool_id: "pool-b".into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, WarmPoolV2StoreError::Superseded));

    // Stale fence (DB advanced to fence 2 while caller holds fence 1) must return StaleFence.
    let live_ctx = synthetic_op_ctx(
        "sbx-stale",
        "create:sbx-stale",
        "member-a",
        now,
        now + 60_000,
    );
    let mut newer_ctx = live_ctx.clone();
    newer_ctx.lease = live_ctx
        .lease
        .take_over("member-b".into(), now + 100)
        .unwrap();
    insert_provisioning_sandbox(&db, &newer_ctx, "acct:bob").await;
    let err = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx: live_ctx,
            owner_id: SubjectId::new("acct:bob"),
            pool_id: "pool-b".into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap_err();
    assert!(matches!(err, WarmPoolV2StoreError::StaleFence));
    assert_eq!(
        store
            .get_target("pool-b")
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn tx_claim_guard_promotes_sole_bootstrap_preparing_default_when_enabled() {
    let (db, store) = open_migrated_test_db("wp2_bootstrap_promote").await;
    let now = now_ms();
    store
        .bootstrap_seed_lane_releases(Some("example.invalid/runtime:v1"), None, now)
        .await
        .unwrap();
    store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-boot-1".into(),
            target_image: "example.invalid/runtime:v1".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 1,
            configuration: None,
            op_id: "stage:boot-1".into(),
            owner_member: "member-a".into(),
            now_ms: now,
        })
        .await
        .unwrap();

    let ctx = synthetic_op_ctx("sbx-boot", "create:sbx-boot", "member-a", now, now + 60_000);
    insert_provisioning_sandbox(&db, &ctx, "acct:carol").await;
    let receipt = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx,
            owner_id: SubjectId::new("acct:carol"),
            pool_id: "pool-boot-1".into(),
            allow_cold_fallback_activation: true,
            now_ms: now + 10,
        })
        .await
        .unwrap();
    assert!(receipt.promoted_from_preparing);
    let pool = store.get_target("pool-boot-1").await.unwrap().unwrap();
    assert_eq!(pool.target.status, WarmPoolStatus::Active);
    assert_eq!(pool.target.active_claims, 1);

    // Ensure non-sole second candidate cannot bypass promotion gate.
    let stage2 = store
        .tx_stage_lane_candidate(&StageLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_release_seq: None,
            pool_id: "pool-boot-2".into(),
            target_image: "example.invalid/runtime:v2".into(),
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 1,
            configuration: None,
            op_id: "stage:boot-2".into(),
            owner_member: "member-a".into(),
            now_ms: now + 20,
        })
        .await
        .unwrap();
    let promoted = store
        .tx_promote_lane_candidate(&PromoteLaneCandidateInput {
            lane: WarmPoolLane::Agent,
            expected_lane_fence: Some(stage2.lane.release.op_lease.unwrap().op_fence),
            candidate_pool_id: "pool-boot-2".into(),
            candidate_release_seq: stage2.candidate_target.target.release_seq,
            owner_member: "member-a".into(),
            cooldown_ms: 120_000,
            now_ms: now + 30,
        })
        .await
        .unwrap();
    assert_eq!(promoted.superseded_pool_id.as_deref(), Some("pool-boot-1"));

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn fifty_way_adopt_vs_pool_claim_cleanup_race_never_double_decrements() {
    let (db, store) = open_migrated_test_db("wp2_50way_race").await;
    let store = Arc::new(store);
    let now = now_ms();
    seed_active_pool(
        &db,
        "pool-race",
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        now,
    )
    .await;

    for round in 0..50_u64 {
        let sandbox_id = SandboxId(format!("prep-race-{round}"));
        let receipt = store
            .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
                sandbox_id: sandbox_id.clone(),
                op_id: format!("refill-race-{round}"),
                op_fence: 1,
                generation: 1,
                pool_id: "pool-race".into(),
                now_ms: now + round as i64,
            })
            .await
            .unwrap();
        assert_eq!(
            store
                .get_target("pool-race")
                .await
                .unwrap()
                .unwrap()
                .target
                .active_claims,
            1
        );

        // Activate cleanup and claim it via outbox while adoption races concurrently.
        let activated = store
            .tx_activate_pool_claim_cleanup_on_abort(
                &receipt.debt_key,
                Some("asbx-race"),
                now + round as i64,
            )
            .await
            .unwrap();
        assert_eq!(activated, GuardOutcome::Applied(OutboxStatus::Pending));

        let bucket = layer2_core::sandbox_shard_id(sandbox_id.as_str());
        let due = store
            .outbox()
            .due_in(&[bucket], now + round as i64 + 10_000, 32)
            .await
            .unwrap();
        let row = due
            .into_iter()
            .find(|r| r.debt_key == receipt.debt_key)
            .expect("pending PoolClaimCleanup row");
        let claim_now = now_ms();
        let ClaimOutcome::Claimed(claim_token) = store
            .outbox()
            .claim_in(&row, "member-race", claim_now, claim_now + 30_000)
            .await
            .unwrap()
        else {
            panic!("expected to claim pending PoolClaimCleanup");
        };

        let s_adopt = Arc::clone(&store);
        let s_clean = Arc::clone(&store);
        let ck1 = receipt.claim_key.clone();
        let dk1 = receipt.debt_key.clone();
        let ck2 = receipt.claim_key.clone();
        let settle_now = claim_now + 1;
        let evidence = format!("ev-race-{round}");

        let (adopt_res, clean_res) = tokio::join!(
            s_adopt.tx_commit_prepared_adoption(&ck1, &dk1, settle_now),
            s_clean.outbox().settle_pool_claim_cleanup_tx(
                &claim_token,
                &ck2,
                &evidence,
                settle_now,
            ),
        );

        // Cleanup always wins the Pending row; adoption sees Superseded on the activated guard.
        // Regardless of transaction interleaving, active_claims MUST be exactly 0!
        let mut decrements = 0_u32;
        if let Ok(Some(_)) = adopt_res {
            decrements += 1;
        }
        if let Ok(settled) = clean_res {
            if settled.disposition == WriteDisposition::Applied(OutboxStatus::Settled)
                && settled.decremented_pool_id.is_some()
            {
                decrements += 1;
            }
        }
        assert_eq!(
            decrements, 1,
            "round {round}: exactly one decrement must win"
        );
        assert_eq!(
            store
                .get_target("pool-race")
                .await
                .unwrap()
                .unwrap()
                .target
                .active_claims,
            0,
            "round {round}: active_claims must return to 0 without underflow"
        );
        assert_eq!(
            db.collection::<Document>(POOL_CLAIM_LEASES)
                .count_documents(doc! { "_id": &receipt.claim_key })
                .await
                .unwrap(),
            0
        );
    }

    db.drop().await.unwrap();
}
