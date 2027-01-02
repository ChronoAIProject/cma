//! Live-MongoDB tests for claim guards, adoption, allocation fences, and cleanup races.

use std::sync::Arc;

use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{
    sandbox_shard_id,
    warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTransitionError},
    OutboxStatus, SandboxId, SubjectId,
};
use mongodb::bson::{doc, Bson, Document};

use super::{
    insert_provisioning_sandbox, now_ms, open_migrated_test_db, profile_sha256,
    synthetic_detached_authority, synthetic_op_ctx,
};
use crate::store::{
    outbox_debts::{ClaimOutcome, GuardOutcome, OutboxDebtStore, WriteDisposition, WriterError},
    warm_pools_v2::{
        documents::encode_target, Op1BClaimGuardInput, PoolStatusTransitionInput,
        PreparedRefillGuardInput, PromoteLaneCandidateInput, StageLaneCandidateInput,
        WarmPoolV2Store as _, WarmPoolV2StoreError,
    },
};

async fn seed_active_pool(
    db: &mongodb::Database,
    pool_id: &str,
    mode: WarmPoolMode,
    status: WarmPoolStatus,
    now: i64,
) {
    let row = super::synthetic_pool_target(
        WarmPoolLane::Agent,
        pool_id,
        "example.invalid/runtime:v1",
        mode,
        status,
        now,
    );
    db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .insert_one(encode_target(&row).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cold_claim_cleanup_defers_before_finish_and_keeps_a_superseded_lease() {
    use crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name;

    let (db, store) = open_migrated_test_db("wp2_cleanup_finality").await;
    let now = now_ms();
    let sandbox_id = "sbx-cleanup-finality";
    let pool_id = "pool-cleanup-finality";
    seed_active_pool(
        &db,
        pool_id,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        now,
    )
    .await;
    let ctx = synthetic_op_ctx(
        sandbox_id,
        "create:cleanup-finality",
        "member-a",
        now,
        now + 60_000,
    );
    insert_provisioning_sandbox(&db, &ctx, "acct:alice").await;
    let receipt = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx,
            owner_id: SubjectId::new("acct:alice"),
            pool_id: pool_id.into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap();
    store
        .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, None, now)
        .await
        .unwrap();
    let debts = OutboxDebtStore::new(&db);
    let row = debts
        .due_in(&[sandbox_shard_id(sandbox_id)], now + 10_000, 32)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.debt_key == receipt.debt_key)
        .unwrap();
    let claimed_at = now_ms();
    let ClaimOutcome::Claimed(claim) = debts
        .claim_in(&row, "member-a", claimed_at, claimed_at + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected the pending cleanup claim");
    };
    let attempt_at = claimed_at + 1;
    let mut expired = claim.clone();
    expired.expires_at_ms = attempt_at;

    let guards = db.collection::<Document>(OUTBOX_DEBTS);
    let leases = db.collection::<Document>(POOL_CLAIM_LEASES);
    let guard_filter = doc! { "_id": &receipt.debt_key };
    let lease_filter = doc! { "_id": &receipt.claim_key };
    let pending_guard = guards
        .find_one(guard_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let pending_lease = leases
        .find_one(lease_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let claim_name = normalize_k8s_claim_name(&receipt.claim_name);
    let bare_absence = format!("k8s-claim-absent:{claim_name}");
    let uid_absence = format!("k8s-claim-absent:{claim_name}:uid:original-claim");
    for (evidence, deferred) in [(&bare_absence, true), (&uid_absence, false)] {
        let result = debts
            .settle_pool_claim_cleanup_tx(&expired, &receipt.claim_key, evidence, attempt_at)
            .await
            .unwrap();
        assert_eq!(result.disposition, WriteDisposition::Superseded);
        assert_eq!(result.deferred_for_finality, deferred);
        assert_eq!(result.decremented_pool_id, None);
        assert_eq!(
            guards
                .find_one(guard_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&pending_guard)
        );
        assert_eq!(
            leases
                .find_one(lease_filter.clone())
                .await
                .unwrap()
                .as_ref(),
            Some(&pending_lease)
        );
        assert_eq!(
            store
                .get_target(pool_id)
                .await
                .unwrap()
                .unwrap()
                .target
                .active_claims,
            1
        );
    }

    seed_active_pool(
        &db,
        "other-pool",
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        now,
    )
    .await;
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let own_filter = doc! { "_id": pool_id };
    let other_filter = doc! { "_id": "other-pool" };
    targets
        .update_one(
            other_filter.clone(),
            doc! { "$set": { "active_claims": 1_i64 } },
        )
        .await
        .unwrap();
    let original_target = targets.find_one(own_filter.clone()).await.unwrap();
    let other_target = targets.find_one(other_filter.clone()).await.unwrap();
    let mut foreign_lease = pending_lease.clone();
    foreign_lease.insert("pool_id", "other-pool");
    leases
        .replace_one(lease_filter.clone(), foreign_lease.clone())
        .await
        .unwrap();
    assert!(matches!(
        debts
            .settle_pool_claim_cleanup_tx(&claim, &receipt.claim_key, &uid_absence, attempt_at)
            .await,
        Err(WriterError::Invalid(
            "pool claim cleanup lease does not belong to the settled pool"
        )),
    ));
    assert_eq!(
        guards.find_one(guard_filter.clone()).await.unwrap(),
        Some(pending_guard)
    );
    assert_eq!(
        leases.find_one(lease_filter.clone()).await.unwrap(),
        Some(foreign_lease)
    );
    assert_eq!(targets.find_one(own_filter).await.unwrap(), original_target);
    assert_eq!(targets.find_one(other_filter).await.unwrap(), other_target);
    leases
        .replace_one(lease_filter.clone(), pending_lease)
        .await
        .unwrap();

    let applied = debts
        .settle_pool_claim_cleanup_tx(&claim, &receipt.claim_key, &uid_absence, attempt_at)
        .await
        .unwrap();
    assert_eq!(
        applied.disposition,
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert!(!applied.deferred_for_finality);
    assert_eq!(applied.decremented_pool_id.as_deref(), Some(pool_id));
    assert!(leases.find_one(lease_filter).await.unwrap().is_none());
    assert_eq!(
        store
            .get_target(pool_id)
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
            expected_selected: None,
            pool_id: "pool-a".into(),
            expected_revision: store.get_target("pool-a").await.unwrap().unwrap().revision,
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
            expected_selected: None,
            pool_id: "pool-a".into(),
            expected_revision: store.get_target("pool-a").await.unwrap().unwrap().revision,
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
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let guards = db.collection::<Document>(OUTBOX_DEBTS);
    let leases = db.collection::<Document>(POOL_CLAIM_LEASES);
    let guard_filter = doc! { "_id": &first.debt_key };
    let lease_filter = doc! { "_id": &first.claim_key };
    let original_guard = guards
        .find_one(guard_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let original_lease = leases
        .find_one(lease_filter.clone())
        .await
        .unwrap()
        .unwrap();
    targets
        .update_one(
            doc! { "_id": "pool-a" },
            doc! { "$set": { "active_claims": 0_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        store
            .tx_commit_adoption_and_detach(
                &first.claim_key,
                &first.debt_key,
                &ctx,
                &authority,
                now + 4
            )
            .await,
        Err(WarmPoolV2StoreError::Conflict("active_claims_underflow"))
    ));
    assert_eq!(
        guards.find_one(guard_filter).await.unwrap(),
        Some(original_guard)
    );
    assert_eq!(
        leases.find_one(lease_filter).await.unwrap(),
        Some(original_lease)
    );
    targets
        .update_one(
            doc! { "_id": "pool-a" },
            doc! { "$set": { "active_claims": 1_i64 } },
        )
        .await
        .unwrap();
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
    let adopted_target = db
        .collection::<Document>(WARM_POOL_TARGETS_V2)
        .find_one(doc! { "_id": "pool-a" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        adopted_target.get_i64("last_detached_at_ms").unwrap(),
        now + 5
    );
    assert_eq!(adopted_target.get_i64("updated_at_ms").unwrap(), now + 5);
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
async fn fast_claim_and_adoption_reject_malformed_storage_atomically() {
    let (db, store) = open_migrated_test_db("wp2_claim_scalar").await;
    let now = now_ms();
    for id in ["pool-a", "pool-b"] {
        seed_active_pool(
            &db,
            id,
            WarmPoolMode::LaneDefault,
            WarmPoolStatus::Active,
            now,
        )
        .await;
    }
    let sandbox_id = "sbx-claim-guards";
    let ctx = synthetic_op_ctx(
        sandbox_id,
        "create:claim-guards",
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
    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let guards = db.collection::<Document>(OUTBOX_DEBTS);
    let leases = db.collection::<Document>(POOL_CLAIM_LEASES);
    let sandboxes = &store.sandboxes;
    let pool_filter = doc! { "_id": "pool-a" };
    let other_filter = doc! { "_id": "pool-b" };
    let sandbox_filter = doc! { "_id": sandbox_id };
    targets
        .update_one(
            other_filter.clone(),
            doc! { "$set": { "active_claims": 1_i64 } },
        )
        .await
        .unwrap();
    let other = targets.find_one(other_filter.clone()).await.unwrap();
    let target = targets
        .find_one(pool_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let sandbox = sandboxes.find_one(sandbox_filter.clone()).await.unwrap();
    for (field, value) in [
        ("status", Bson::Array(vec![Bson::from("active")])),
        ("mode", Bson::Array(vec![Bson::from("lane_default")])),
        ("target_replicas", Bson::Array(vec![Bson::Int32(1)])),
        ("target_replicas", Bson::Double(1.0)),
    ] {
        let mut malformed = target.clone();
        malformed.insert(field, value);
        targets
            .replace_one(pool_filter.clone(), malformed.clone())
            .bypass_document_validation(true)
            .await
            .unwrap();
        assert!(
            store.tx_select_pool_and_guard_claim(&input).await.is_err(),
            "{field}"
        );
        assert_eq!(
            targets.find_one(pool_filter.clone()).await.unwrap(),
            Some(malformed)
        );
        assert_eq!(guards.count_documents(doc! {}).await.unwrap(), 0);
        assert_eq!(leases.count_documents(doc! {}).await.unwrap(), 0);
        assert_eq!(
            sandboxes.find_one(sandbox_filter.clone()).await.unwrap(),
            sandbox
        );
    }
    targets
        .replace_one(pool_filter.clone(), target)
        .await
        .unwrap();

    let receipt = store.tx_select_pool_and_guard_claim(&input).await.unwrap();
    assert!(!receipt.replayed);
    let guard_filter = doc! { "_id": &receipt.debt_key };
    let lease_filter = doc! { "_id": &receipt.claim_key };
    let guard = guards
        .find_one(guard_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let lease = leases
        .find_one(lease_filter.clone())
        .await
        .unwrap()
        .unwrap();
    let target = targets.find_one(pool_filter.clone()).await.unwrap();
    let sandbox = sandboxes.find_one(sandbox_filter.clone()).await.unwrap();
    let authority = synthetic_detached_authority(
        sandbox_id,
        "pool-a",
        &receipt.claim_name,
        "example.invalid/runtime:v1",
    );
    let mut other_fence = lease.clone();
    other_fence.insert("op_fence", i64::try_from(receipt.op_fence).unwrap() + 1);
    leases
        .replace_one(lease_filter.clone(), other_fence.clone())
        .await
        .unwrap();
    for existing_guard in [true, false] {
        if !existing_guard {
            guards.delete_one(guard_filter.clone()).await.unwrap();
        }
        assert!(matches!(
            store.tx_select_pool_and_guard_claim(&input).await,
            Err(WarmPoolV2StoreError::Conflict(
                "pool_claim_lease_replay_mismatch"
            ))
        ));
        assert_eq!(
            guards.find_one(guard_filter.clone()).await.unwrap(),
            existing_guard.then(|| guard.clone())
        );
        assert_eq!(
            leases.find_one(lease_filter.clone()).await.unwrap(),
            Some(other_fence.clone())
        );
        assert_eq!(targets.find_one(pool_filter.clone()).await.unwrap(), target);
    }
    guards.insert_one(guard.clone()).await.unwrap();

    for (field, value, debt_field) in [
        (
            "status",
            Bson::Array(vec![Bson::from("guard_pending")]),
            true,
        ),
        (
            "kind",
            Bson::Array(vec![Bson::from("pool_claim_cleanup")]),
            true,
        ),
        ("pool_id", Bson::Array(vec![Bson::from("pool-a")]), false),
        ("pool_id", Bson::from("pool-b"), false),
    ] {
        let mut observed_guard = guard.clone();
        let mut observed_lease = lease.clone();
        if debt_field {
            observed_guard.insert(field, value);
        } else {
            observed_lease.insert(field, value);
        }
        guards
            .replace_one(guard_filter.clone(), observed_guard.clone())
            .bypass_document_validation(true)
            .await
            .unwrap();
        leases
            .replace_one(lease_filter.clone(), observed_lease.clone())
            .bypass_document_validation(true)
            .await
            .unwrap();
        assert!(
            store
                .tx_commit_adoption_and_detach(
                    &receipt.claim_key,
                    &receipt.debt_key,
                    &ctx,
                    &authority,
                    now + 1,
                )
                .await
                .is_err(),
            "{field}"
        );
        assert_eq!(
            guards.find_one(guard_filter.clone()).await.unwrap(),
            Some(observed_guard)
        );
        assert_eq!(
            leases.find_one(lease_filter.clone()).await.unwrap(),
            Some(observed_lease)
        );
        assert_eq!(targets.find_one(pool_filter.clone()).await.unwrap(), target);
        assert_eq!(targets.find_one(other_filter.clone()).await.unwrap(), other);
        assert_eq!(
            sandboxes.find_one(sandbox_filter.clone()).await.unwrap(),
            sandbox
        );
    }
    guards
        .replace_one(guard_filter.clone(), guard)
        .await
        .unwrap();
    leases
        .replace_one(lease_filter.clone(), lease)
        .await
        .unwrap();
    assert_eq!(
        store
            .tx_commit_adoption_and_detach(
                &receipt.claim_key,
                &receipt.debt_key,
                &ctx,
                &authority,
                now + 1,
            )
            .await
            .unwrap()
            .as_deref(),
        Some("pool-a")
    );

    let adopted = guards
        .find_one(guard_filter.clone())
        .await
        .unwrap()
        .unwrap();
    // Restore an eligible parent with no detached authority. Only the actual adoption
    // receipt can authorize replay once the lease has been removed.
    let parent = sandbox.unwrap();
    sandboxes
        .replace_one(sandbox_filter.clone(), parent.clone())
        .await
        .unwrap();
    let after_target = targets.find_one(pool_filter.clone()).await.unwrap();
    for evidence in [
        Bson::from("k8s-claim-absent:claim"),
        Bson::Array(vec![Bson::from("pool_claim_adopted")]),
    ] {
        let mut malformed = adopted.clone();
        malformed
            .get_document_mut("settlement")
            .unwrap()
            .insert("evidence_id", evidence);
        guards
            .replace_one(guard_filter.clone(), malformed.clone())
            .bypass_document_validation(true)
            .await
            .unwrap();
        assert!(matches!(
            store.tx_select_pool_and_guard_claim(&input).await,
            Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
        ));
        assert!(matches!(
            store
                .tx_commit_adoption_and_detach(
                    &receipt.claim_key,
                    &receipt.debt_key,
                    &ctx,
                    &authority,
                    now + 2,
                )
                .await,
            Err(WarmPoolV2StoreError::Outbox(WriterError::Superseded))
        ));
        assert_eq!(
            guards.find_one(guard_filter.clone()).await.unwrap(),
            Some(malformed)
        );
        assert_eq!(
            sandboxes.find_one(sandbox_filter.clone()).await.unwrap(),
            Some(parent.clone())
        );
        assert_eq!(
            targets.find_one(pool_filter.clone()).await.unwrap(),
            after_target
        );
        assert_eq!(targets.find_one(other_filter.clone()).await.unwrap(), other);
        assert!(leases
            .find_one(lease_filter.clone())
            .await
            .unwrap()
            .is_none());
    }
    guards
        .replace_one(guard_filter.clone(), adopted.clone())
        .await
        .unwrap();
    assert!(
        store
            .tx_select_pool_and_guard_claim(&input)
            .await
            .unwrap()
            .replayed
    );
    assert_eq!(
        store
            .tx_commit_adoption_and_detach(
                &receipt.claim_key,
                &receipt.debt_key,
                &ctx,
                &authority,
                now + 2,
            )
            .await
            .unwrap(),
        None
    );
    assert_eq!(guards.find_one(guard_filter).await.unwrap(), Some(adopted));
    assert_eq!(targets.find_one(pool_filter).await.unwrap(), after_target);
    assert_eq!(targets.find_one(other_filter).await.unwrap(), other);
    assert!(leases.find_one(lease_filter).await.unwrap().is_none());
    assert!(sandboxes
        .find_one(sandbox_filter)
        .await
        .unwrap()
        .unwrap()
        .contains_key("warm_pool_v2_detached_authority"));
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
    // A Preparing target goes through the sequential claim writer.
    let guard = db
        .collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! { "_id": &receipt.debt_key })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(guard.get_str("status").unwrap(), "guard_pending");
    let payload = guard.get_document("payload").unwrap();
    for field in [
        "claim_uid",
        "last_known_sandbox_name",
        "last_known_sandbox_uid",
        "last_known_pvc_uid",
    ] {
        assert!(!payload.contains_key(field), "{field}");
    }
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

        // Cleanup owns the Pending guard. Adoption may observe the settled replay.
        assert!(
            matches!(
                adopt_res,
                Err(WarmPoolV2StoreError::Outbox(WriterError::Superseded)) | Ok(None)
            ),
            "round {round}: unexpected adoption result {adopt_res:?}"
        );
        let settled = clean_res.unwrap();
        assert_eq!(
            settled.disposition,
            WriteDisposition::Applied(OutboxStatus::Settled),
            "round {round}: cleanup must win without a retry"
        );
        assert_eq!(settled.decremented_pool_id.as_deref(), Some("pool-race"));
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
