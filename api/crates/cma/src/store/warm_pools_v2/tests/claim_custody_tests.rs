//! Live-MongoDB tests for claim custody during a numbered cold Create.
//!
//! Journaled rollback keeps the operation fence and leaves the executing
//! phase. A v2 claim admitted before that stays with `PoolClaimCleanup` until
//! cleanup settles it, and an adopted claim is never admitted a second time.

use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{
    sandbox::lifecycle::OpExecPhase,
    warm_pool::{
        pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    },
    OutboxStatus, SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Database,
};

use super::{
    now_ms, open_migrated_test_db, profile_sha256, provisioning_row, synthetic_detached_authority,
    synthetic_op_ctx,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{
        ClaimOutcome, GuardOutcome, PoolClaimSettlement, WriteDisposition,
        POOL_CLAIM_ADOPTED_EVIDENCE,
    },
    sandbox_admission::atomic_create::{
        cold_allocation_dispatch, journaled_cold_allocation_dispatch,
    },
    warm_pools_v2::{
        documents::encode_target, ClaimGuardReceipt, MongoWarmPoolV2Store, Op1BClaimGuardInput,
        PreparedRefillGuardInput, WarmPoolTargetDoc, WarmPoolV2Store as _, WarmPoolV2StoreError,
    },
};

const POOL: &str = "pool-k1";
const OWNER: &str = "acct:k1";
const IMAGE: &str = "example.invalid/runtime:v1";

async fn seed_pool(db: &Database) {
    let now = now_ms();
    let lease = PoolOpLease::successor(
        None,
        format!("seed:{POOL}"),
        PoolOpKind::PrepareCandidate,
        "member-a".into(),
        now,
    )
    .unwrap();
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: POOL.into(),
            shard_id: pool_shard_id(POOL),
            lane_machine: false,
            mode: WarmPoolMode::LaneDefault,
            status: WarmPoolStatus::Active,
            isolation_profile_sha256: profile_sha256(),
            target_replicas: 2,
            operator_replicas: None,
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: now,
            idle_ttl_ms: None,
            op_lease: Some(lease),
        },
        image: IMAGE.into(),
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

fn create_ctx(sandbox: &str) -> OperationContext {
    let now = now_ms();
    synthetic_op_ctx(
        sandbox,
        &format!("create:{sandbox}"),
        "member-a",
        now,
        now + 60_000,
    )
}

async fn insert_create(db: &Database, ctx: &OperationContext, marker: Option<Document>) {
    db.collection::<Document>("sandboxes")
        .insert_one(provisioning_row(ctx, OWNER, marker))
        .await
        .unwrap();
}

/// Mark rollback by leaving the executing phase under the same operation fence.
async fn set_phase(db: &Database, ctx: &OperationContext, phase: OpExecPhase) {
    let updated = db
        .collection::<Document>("sandboxes")
        .update_one(
            doc! {
                "_id": ctx.sandbox_id.as_str(),
                "op_lease.op_fence": i64::try_from(ctx.lease.op_fence).unwrap(),
            },
            doc! { "$set": { "op_lease.phase": mongodb::bson::serialize_to_bson(&phase).unwrap() } },
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
}

fn claim(ctx: &OperationContext) -> Op1BClaimGuardInput {
    Op1BClaimGuardInput {
        ctx: ctx.clone(),
        owner_id: SubjectId::new(OWNER),
        pool_id: POOL.into(),
        allow_cold_fallback_activation: false,
        now_ms: now_ms(),
    }
}

async fn adopt(
    store: &MongoWarmPoolV2Store,
    ctx: &OperationContext,
    receipt: &ClaimGuardReceipt,
) -> Result<Option<String>, WarmPoolV2StoreError> {
    let authority =
        synthetic_detached_authority(ctx.sandbox_id.as_str(), POOL, &receipt.claim_name, IMAGE);
    store
        .tx_commit_adoption_and_detach(
            &receipt.claim_key,
            &receipt.debt_key,
            ctx,
            &authority,
            now_ms(),
        )
        .await
}

async fn active_claims(store: &MongoWarmPoolV2Store) -> u64 {
    store
        .get_target(POOL)
        .await
        .unwrap()
        .unwrap()
        .target
        .active_claims
}

async fn leases(db: &Database) -> u64 {
    db.collection::<Document>(POOL_CLAIM_LEASES)
        .count_documents(doc! {})
        .await
        .unwrap()
}

async fn debt(db: &Database, receipt: &ClaimGuardReceipt) -> Document {
    db.collection::<Document>(OUTBOX_DEBTS)
        .find_one(doc! { "_id": &receipt.debt_key })
        .await
        .unwrap()
        .unwrap()
}

async fn sandbox(db: &Database, ctx: &OperationContext) -> Document {
    db.collection::<Document>("sandboxes")
        .find_one(doc! { "_id": ctx.sandbox_id.as_str() })
        .await
        .unwrap()
        .unwrap()
}

/// Claim the activated cleanup as the outbox worker does and record proven absence.
async fn settle_cleanup(
    store: &MongoWarmPoolV2Store,
    ctx: &OperationContext,
    receipt: &ClaimGuardReceipt,
) -> PoolClaimSettlement {
    let now = now_ms();
    let bucket = layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str());
    let row = store
        .outbox()
        .due_in(&[bucket], now + 10_000, 32)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.debt_key == receipt.debt_key)
        .expect("pending PoolClaimCleanup row");
    let ClaimOutcome::Claimed(token) = store
        .outbox()
        .claim_in(&row, "member-cleanup", now, now + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected to claim the pending PoolClaimCleanup");
    };
    let k8s_claim =
        crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(&receipt.claim_name);
    let evidence = format!("k8s-claim-absent:{k8s_claim}:uid:claim-uid-k1");
    store
        .outbox()
        .settle_pool_claim_cleanup_tx(&token, &receipt.claim_key, &evidence, now + 1)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn draining_claim_diagnostic_reads_only_exact_pool_guards_with_a_limit() {
    let (db, store) = open_migrated_test_db("wp2_drain_claim_diagnostic").await;
    seed_pool(&db).await;
    let ctx = create_ctx("sbx-diagnostic-provision");
    insert_create(&db, &ctx, Some(cold_allocation_dispatch(&ctx).unwrap())).await;
    let provision = store
        .tx_select_pool_and_guard_claim(&claim(&ctx))
        .await
        .unwrap();
    let refill = store
        .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
            sandbox_id: SandboxId("sbx-diagnostic-refill".into()),
            op_id: "refill-fixture".into(),
            op_fence: 1,
            generation: 1,
            pool_id: POOL.into(),
            now_ms: now_ms(),
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .tx_activate_pool_claim_cleanup_on_abort(&provision.debt_key, None, now_ms())
            .await
            .unwrap(),
        GuardOutcome::Applied(OutboxStatus::Pending)
    );
    let guards = db.collection::<Document>(OUTBOX_DEBTS);
    // Set one recorded outcome as the worker could have left it. Match the
    // known error token without carrying any free-form Mongo error into logs.
    guards
        .update_one(
            doc! {"_id": &provision.debt_key},
            doc! {"$set": {"status": "dead_letter", "last_error": "authority_mismatch"}},
        )
        .await
        .unwrap();
    let rows = store.pending_claim_diagnostics(POOL).await.unwrap();
    assert_eq!(rows.len(), 2);
    let provisioning = rows
        .iter()
        .find(|row| row.guard_id == provision.debt_key)
        .unwrap();
    assert_eq!(provisioning.origin_operation_kind, "provision_sandbox");
    assert_eq!(provisioning.cleanup_outcome, "dead_letter");
    assert_eq!(provisioning.cleanup_error, Some("authority_mismatch"));
    let prepared = rows
        .iter()
        .find(|row| row.guard_id == refill.debt_key)
        .unwrap();
    assert_eq!(prepared.origin_operation_kind, "prepared_refill");
    assert_eq!(prepared.cleanup_outcome, "guard_pending");
    assert_eq!(prepared.cleanup_error, None);

    // A deterministic guard ID alone cannot attribute a foreign pool or claim.
    guards
        .update_one(
            doc! {"_id": &refill.debt_key},
            doc! {"$set": {"payload.pool_id": "different-pool"}},
        )
        .await
        .unwrap();
    let rows = store.pending_claim_diagnostics(POOL).await.unwrap();
    let missing = rows
        .iter()
        .find(|row| row.guard_id == refill.debt_key)
        .unwrap();
    assert_eq!(missing.cleanup_outcome, "guard_missing");
    assert_eq!(missing.origin_operation_kind, "unknown");
    assert!(store
        .pending_claim_diagnostics("different-pool")
        .await
        .unwrap()
        .is_empty());
    guards
        .update_one(
            doc! {"_id": &refill.debt_key},
            doc! {"$set": {"payload.pool_id": POOL, "payload.claim_key": &provision.claim_key}},
        )
        .await
        .unwrap();
    let rows = store.pending_claim_diagnostics(POOL).await.unwrap();
    let mismatch = rows
        .iter()
        .find(|row| row.guard_id == refill.debt_key)
        .unwrap();
    assert_eq!(mismatch.cleanup_outcome, "guard_mismatch");
    assert_eq!(mismatch.origin_operation_kind, "unknown");
    assert_eq!(active_claims(&store).await, 2);
    assert_eq!(leases(&db).await, 2);

    for index in 0..7 {
        store
            .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
                sandbox_id: SandboxId(format!("sbx-diagnostic-{index}")),
                op_id: "refill-fixture".into(),
                op_fence: 1,
                generation: 1,
                pool_id: POOL.into(),
                now_ms: now_ms(),
            })
            .await
            .unwrap();
    }
    assert_eq!(
        store.pending_claim_diagnostics(POOL).await.unwrap().len(),
        8
    );
    assert_eq!(active_claims(&store).await, 9);
    assert_eq!(leases(&db).await, 9);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn claim_guard_requires_this_creates_plain_or_journaled_k1_dispatch_marker() {
    let (db, store) = open_migrated_test_db("wp2_k1_marker").await;
    seed_pool(&db).await;

    // The Create has yet to record its allocation dispatch.
    let unmarked = create_ctx("sbx-k1-unmarked");
    insert_create(&db, &unmarked, None).await;
    // Another operation's dispatch does not qualify this one.
    let foreign = create_ctx("sbx-k1-foreign");
    let mut other = foreign.clone();
    other.lease.op_id = "create:another-operation".into();
    insert_create(
        &db,
        &foreign,
        Some(cold_allocation_dispatch(&other).unwrap()),
    )
    .await;
    for ctx in [&unmarked, &foreign] {
        let refused = store.tx_select_pool_and_guard_claim(&claim(ctx)).await;
        assert!(
            matches!(refused, Err(WarmPoolV2StoreError::Superseded)),
            "{refused:?}"
        );
    }
    assert_eq!(active_claims(&store).await, 0);
    assert_eq!(leases(&db).await, 0);
    assert_eq!(
        db.collection::<Document>(OUTBOX_DEBTS)
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );

    // The Create records a plain or journaled dispatch marker before posting to the provider.
    let plain = create_ctx("sbx-k1-plain");
    insert_create(&db, &plain, Some(cold_allocation_dispatch(&plain).unwrap())).await;
    let journaled = create_ctx("sbx-k1-journaled");
    let marker = journaled_cold_allocation_dispatch(&journaled).unwrap();
    insert_create(&db, &journaled, Some(marker)).await;
    for ctx in [&plain, &journaled] {
        let receipt = store
            .tx_select_pool_and_guard_claim(&claim(ctx))
            .await
            .unwrap();
        assert!(!receipt.replayed);
    }
    assert_eq!(active_claims(&store).await, 2);
    assert_eq!(leases(&db).await, 2);

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn k1_rollback_before_adoption_leaves_the_claim_to_pool_claim_cleanup() {
    let (db, store) = open_migrated_test_db("wp2_k1_rollback_guarded").await;
    seed_pool(&db).await;
    let ctx = create_ctx("sbx-k1-guarded");
    insert_create(
        &db,
        &ctx,
        Some(journaled_cold_allocation_dispatch(&ctx).unwrap()),
    )
    .await;
    let receipt = store
        .tx_select_pool_and_guard_claim(&claim(&ctx))
        .await
        .unwrap();
    assert!(!receipt.replayed);

    // Rollback fences the Create while the provider claim POST is in flight.
    set_phase(&db, &ctx, OpExecPhase::FencingRollback).await;
    let adoption = adopt(&store, &ctx, &receipt).await;
    assert!(
        matches!(adoption, Err(WarmPoolV2StoreError::Superseded)),
        "{adoption:?}"
    );
    let replay = store.tx_select_pool_and_guard_claim(&claim(&ctx)).await;
    assert!(
        matches!(replay, Err(WarmPoolV2StoreError::Superseded)),
        "{replay:?}"
    );
    // Neither refusal moved custody: the guard, the lease and the count are unchanged.
    assert_eq!(
        debt(&db, &receipt).await.get_str("status").unwrap(),
        "guard_pending"
    );
    assert_eq!(leases(&db).await, 1);
    assert_eq!(active_claims(&store).await, 1);
    assert!(!sandbox(&db, &ctx)
        .await
        .contains_key("warm_pool_v2_detached_authority"));

    // The refused adoption activates cleanup, which now owns the claim.
    let activated = store
        .tx_activate_pool_claim_cleanup_on_abort(
            &receipt.debt_key,
            Some("asbx-k1-guarded"),
            now_ms(),
        )
        .await
        .unwrap();
    assert_eq!(activated, GuardOutcome::Applied(OutboxStatus::Pending));
    // Even under a current fence, no second POST may race the active cleanup.
    set_phase(&db, &ctx, OpExecPhase::Executing).await;
    let racing = store.tx_select_pool_and_guard_claim(&claim(&ctx)).await;
    assert!(
        matches!(
            racing,
            Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
        ),
        "{racing:?}"
    );

    let settled = settle_cleanup(&store, &ctx, &receipt).await;
    assert_eq!(
        settled.disposition,
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(settled.decremented_pool_id.as_deref(), Some(POOL));
    assert_eq!(active_claims(&store).await, 0);
    assert_eq!(leases(&db).await, 0);
    let closed = debt(&db, &receipt).await;
    assert_eq!(closed.get_str("status").unwrap(), "settled");
    assert_ne!(
        closed
            .get_document("settlement")
            .ok()
            .and_then(|settlement| settlement.get_str("evidence_id").ok()),
        Some(POOL_CLAIM_ADOPTED_EVIDENCE)
    );
    // A settled cleanup leaves this origin no custody for an unguarded claim.
    let after = store.tx_select_pool_and_guard_claim(&claim(&ctx)).await;
    assert!(
        matches!(
            after,
            Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
        ),
        "{after:?}"
    );
    assert_eq!(active_claims(&store).await, 0);
    assert_eq!(leases(&db).await, 0);

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn k1_rollback_after_adoption_keeps_settled_custody_without_readmitting_the_claim() {
    let (db, store) = open_migrated_test_db("wp2_k1_rollback_adopted").await;
    seed_pool(&db).await;
    let ctx = create_ctx("sbx-k1-adopted");
    insert_create(
        &db,
        &ctx,
        Some(journaled_cold_allocation_dispatch(&ctx).unwrap()),
    )
    .await;
    let receipt = store
        .tx_select_pool_and_guard_claim(&claim(&ctx))
        .await
        .unwrap();
    let authority =
        synthetic_detached_authority(ctx.sandbox_id.as_str(), POOL, &receipt.claim_name, IMAGE);
    let (decremented, wake) = store
        .tx_commit_adoption_and_detach_with_wake(
            &receipt.claim_key,
            &receipt.debt_key,
            &ctx,
            &authority,
            now_ms(),
        )
        .await
        .unwrap();
    assert_eq!(decremented.as_deref(), Some(POOL));
    assert!(!wake, "steady-state adoption must commit through ordered bulk write");
    let adopted = debt(&db, &receipt).await;
    assert_eq!(adopted.get_str("status").unwrap(), "settled");
    assert_eq!(
        adopted
            .get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        POOL_CLAIM_ADOPTED_EVIDENCE
    );
    // The same transaction recorded the adopted claim on the Sandbox.
    let recorded = sandbox(&db, &ctx).await;
    let authority = recorded
        .get_document("warm_pool_v2_detached_authority")
        .unwrap();
    assert_eq!(authority.get_str("claim_name").unwrap(), receipt.claim_name);

    // A worker that lost the reply replays before saving the Home. It observes
    // the same claim again without a second lease or count.
    let replay = store
        .tx_select_pool_and_guard_claim(&claim(&ctx))
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.claim_key, receipt.claim_key);
    assert_eq!(replay.debt_key, receipt.debt_key);
    // The replayed receipt names the original operation, Claim and pool.
    assert_eq!(replay.op_id, receipt.op_id);
    assert_eq!(replay.op_fence, receipt.op_fence);
    assert_eq!(replay.claim_name, receipt.claim_name);
    assert_eq!(replay.pool_id, receipt.pool_id);
    assert_eq!(adopt(&store, &ctx, &receipt).await.unwrap(), None);
    assert_eq!(active_claims(&store).await, 0);
    assert_eq!(leases(&db).await, 0);
    // The original adoption remains the recorded settlement of that claim.
    assert_eq!(
        debt(&db, &receipt)
            .await
            .get_document("settlement")
            .unwrap()
            .get_str("evidence_id")
            .unwrap(),
        POOL_CLAIM_ADOPTED_EVIDENCE
    );

    // Journaled rollback fences the Create. The abort path cannot reopen
    // the settled guard, and the origin admits and adopts nothing new.
    set_phase(&db, &ctx, OpExecPhase::FencingRollback).await;
    let activated = store
        .tx_activate_pool_claim_cleanup_on_abort(
            &receipt.debt_key,
            Some("asbx-k1-adopted"),
            now_ms(),
        )
        .await
        .unwrap();
    assert_eq!(activated, GuardOutcome::Existing(OutboxStatus::Settled));
    let readmitted = store.tx_select_pool_and_guard_claim(&claim(&ctx)).await;
    assert!(
        matches!(readmitted, Err(WarmPoolV2StoreError::Superseded)),
        "{readmitted:?}"
    );
    let readopted = adopt(&store, &ctx, &receipt).await;
    assert!(
        matches!(readopted, Err(WarmPoolV2StoreError::Superseded)),
        "{readopted:?}"
    );
    assert_eq!(
        debt(&db, &receipt).await.get_str("status").unwrap(),
        "settled"
    );
    assert_eq!(active_claims(&store).await, 0);
    assert_eq!(leases(&db).await, 0);
    assert_eq!(
        db.collection::<Document>(OUTBOX_DEBTS)
            .count_documents(doc! { "kind": "pool_claim_cleanup", "status": { "$ne": "settled" } })
            .await
            .unwrap(),
        0
    );

    db.drop().await.unwrap();
}
