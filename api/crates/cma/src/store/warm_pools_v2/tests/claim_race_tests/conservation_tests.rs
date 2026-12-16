//! Live-MongoDB 8.0.13 `active_claims` conservation across 100 concurrent claim operations
//! in five variants: success, crash before Kubernetes, crash after Claim, cancel before
//! Txn-2 and prepared refill.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc,
    },
};

use cma_am_mongo_primitives::majority_collection;
use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use layer2_core::{OutboxStatus, SubjectId};
use mongodb::bson::{doc, Document};
use tokio::{sync::Barrier, task::JoinSet};

use super::super::{
    insert_provisioning_sandbox, now_ms, open_migrated_test_db, synthetic_detached_authority,
    synthetic_op_ctx,
};
use super::{
    active_claims, claim_cleanup, debt_states, observe, redrive, rows, seed_active_pool, IMAGE,
    OWNER,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::{
    outbox_debts::{
        GuardOutcome, PoolClaimSettlement, WriteDisposition, WriterError,
        POOL_CLAIM_ADOPTED_EVIDENCE,
    },
    warm_pools_v2::{
        ClaimGuardReceipt, MongoWarmPoolV2Store, Op1BClaimGuardInput, PreparedRefillGuardInput,
        WarmPoolV2Store as _, WarmPoolV2StoreError,
    },
};

const CONSERVE_POOL: &str = "pool-conserve";
const OPERATIONS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Variant {
    Success,
    CrashBeforeKubernetes,
    CrashAfterClaim,
    CancelBeforeTxn2,
    PreparedRefill,
}

const VARIANTS: [Variant; 5] = [
    Variant::Success,
    Variant::CrashBeforeKubernetes,
    Variant::CrashAfterClaim,
    Variant::CancelBeforeTxn2,
    Variant::PreparedRefill,
];

impl Variant {
    /// Whether the claim ends through `PoolClaimCleanup` instead of adoption.
    fn cleans_up(self) -> bool {
        matches!(
            self,
            Self::CrashBeforeKubernetes | Self::CrashAfterClaim | Self::CancelBeforeTxn2
        )
    }
}

/// One identified Create or refill operation with its claim and counted pool effects.
#[derive(Debug)]
struct Operation {
    variant: Variant,
    sandbox_id: String,
    receipt: ClaimGuardReceipt,
    increments: u32,
    decrements: u32,
    store_calls: u32,
}

/// Txn-1 for an Op 1B cold Create, or the prepared-buffer refill (`PoolOp 6`).
async fn admit(
    store: &MongoWarmPoolV2Store,
    variant: Variant,
    ctx: &OperationContext,
    now: i64,
    redrives: &AtomicU32,
) -> Result<ClaimGuardReceipt, WarmPoolV2StoreError> {
    if variant == Variant::PreparedRefill {
        let input = PreparedRefillGuardInput {
            sandbox_id: ctx.sandbox_id.clone(),
            op_id: ctx.lease.op_id.clone(),
            op_fence: 1,
            generation: 1,
            pool_id: CONSERVE_POOL.into(),
            now_ms: now,
        };
        return redrive(redrives, || {
            store.tx_select_pool_for_prepared_refill(&input)
        })
        .await;
    }
    let input = Op1BClaimGuardInput {
        ctx: ctx.clone(),
        owner_id: SubjectId::new(OWNER),
        pool_id: CONSERVE_POOL.into(),
        allow_cold_fallback_activation: false,
        now_ms: now,
    };
    redrive(redrives, || store.tx_select_pool_and_guard_claim(&input)).await
}

/// Phase A: Txn-1 and its re-drive, then the variant's adoption or abort activation.
async fn run_variant(
    store: &MongoWarmPoolV2Store,
    variant: Variant,
    ctx: OperationContext,
    now: i64,
    redrives: &AtomicU32,
) -> Operation {
    let first = admit(store, variant, &ctx, now, redrives).await.unwrap();
    let replay = admit(store, variant, &ctx, now, redrives).await.unwrap();
    assert!(
        !first.replayed && replay.replayed,
        "{variant:?}: Txn-1 re-drive replays"
    );
    assert_eq!(
        (&replay.claim_key, &replay.debt_key),
        (&first.claim_key, &first.debt_key)
    );
    let mut increments = u32::from(!first.replayed) + u32::from(!replay.replayed);
    let mut decrements = 0;
    let sandbox_id = ctx.sandbox_id.as_str().to_owned();
    let name = format!("asbx-{sandbox_id}");
    let (claim_key, debt_key) = (first.claim_key.as_str(), first.debt_key.as_str());
    let authority =
        synthetic_detached_authority(&sandbox_id, CONSERVE_POOL, &first.claim_name, IMAGE);
    let abort_at = now.saturating_sub(5_000);
    let abort_unnamed = || store.tx_activate_pool_claim_cleanup_on_abort(debt_key, None, abort_at);
    let abort_named =
        || store.tx_activate_pool_claim_cleanup_on_abort(debt_key, Some(name.as_str()), abort_at);
    let pending = GuardOutcome::Applied(OutboxStatus::Pending);
    let store_calls = match variant {
        Variant::Success | Variant::PreparedRefill => {
            let detached = if variant == Variant::Success {
                let adopt = || {
                    store.tx_commit_adoption_and_detach(claim_key, debt_key, &ctx, &authority, now)
                };
                (
                    redrive(redrives, adopt).await,
                    redrive(redrives, adopt).await,
                )
            } else {
                let adopt = || store.tx_commit_prepared_adoption(claim_key, debt_key, now);
                (
                    redrive(redrives, adopt).await,
                    redrive(redrives, adopt).await,
                )
            };
            // Txn-2 detaches once; its replay finds no lease and never decrements again.
            assert_eq!(detached.0.unwrap().as_deref(), Some(CONSERVE_POOL));
            assert_eq!(detached.1.unwrap(), None);
            decrements += 1;
            // Adoption keeps custody, so a late Txn-1 re-drive replays without a new lease.
            let readmitted = admit(store, variant, &ctx, now, redrives).await.unwrap();
            increments += u32::from(!readmitted.replayed);
            5
        }
        Variant::CrashBeforeKubernetes => {
            assert_eq!(redrive(redrives, abort_unnamed).await.unwrap(), pending);
            let again = redrive(redrives, abort_unnamed).await.unwrap();
            assert_eq!(again, GuardOutcome::Existing(OutboxStatus::Pending));
            // Cleanup owns the claim, so a re-driven Txn-1 cannot reopen custody.
            let refused = admit(store, variant, &ctx, now, redrives).await;
            assert!(
                matches!(
                    refused,
                    Err(WarmPoolV2StoreError::Conflict("pool_claim_custody_closed"))
                ),
                "{refused:?}"
            );
            5
        }
        Variant::CrashAfterClaim => {
            assert_eq!(redrive(redrives, abort_named).await.unwrap(), pending);
            3
        }
        Variant::CancelBeforeTxn2 => {
            assert_eq!(redrive(redrives, abort_named).await.unwrap(), pending);
            // A late Txn-2 after cancellation is refused and commits no decrement.
            let late = redrive(redrives, || {
                store.tx_commit_adoption_and_detach(claim_key, debt_key, &ctx, &authority, now)
            })
            .await;
            assert!(
                matches!(
                    late,
                    Err(WarmPoolV2StoreError::Outbox(WriterError::Superseded))
                ),
                "{late:?}"
            );
            4
        }
    };
    Operation {
        variant,
        sandbox_id,
        receipt: first,
        increments,
        decrements,
        store_calls,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn hundred_concurrent_claim_operations_conserve_active_claims() {
    let (db, store) = open_migrated_test_db("wp2_conserve_100").await;
    let store = Arc::new(store);
    let targets = majority_collection::<Document>(&db, WARM_POOL_TARGETS_V2);
    let leases = majority_collection::<Document>(&db, POOL_CLAIM_LEASES);
    let debts = majority_collection::<Document>(&db, OUTBOX_DEBTS);
    let now = now_ms();
    seed_active_pool(&db, CONSERVE_POOL, now).await;
    assert_eq!(active_claims(&targets, CONSERVE_POOL).await, 0);

    // 100 identified operations, 20 per variant, each with its own Sandbox.
    let mut specs = Vec::new();
    for index in 0..OPERATIONS {
        let variant = VARIANTS[index % VARIANTS.len()];
        let refill = variant == Variant::PreparedRefill;
        let sandbox_id = format!(
            "{}-conserve-{index:03}",
            if refill { "prep" } else { "sbx" }
        );
        let op_id = format!("{}:{sandbox_id}", if refill { "refill" } else { "create" });
        let ctx = synthetic_op_ctx(&sandbox_id, &op_id, "member-a", now, now + 600_000);
        if !refill {
            insert_provisioning_sandbox(&db, &ctx, OWNER).await;
        }
        specs.push((variant, ctx));
    }

    let redrives = Arc::new(AtomicU32::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let observer = observe(targets.clone(), CONSERVE_POOL, done.clone());
    let start = Arc::new(Barrier::new(OPERATIONS + 1));
    let mut tasks = JoinSet::new();
    for (variant, ctx) in specs {
        let (store, start, redrives) = (store.clone(), start.clone(), redrives.clone());
        tasks.spawn(async move {
            start.wait().await;
            run_variant(&store, variant, ctx, now, &redrives).await
        });
    }
    start.wait().await;
    let mut operations = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        operations.push(joined.expect("operation task must not panic"));
    }

    // Conservation after Phase A: active_claims equals the live leases, which are exactly
    // the claims awaiting cleanup, each joined to its own Sandbox.
    let held: BTreeMap<&str, &str> = operations
        .iter()
        .filter(|op| op.variant.cleans_up())
        .map(|op| (op.receipt.claim_key.as_str(), op.sandbox_id.as_str()))
        .collect();
    let live = rows(&leases, doc! { "pool_id": CONSERVE_POOL }).await;
    let live_joined: BTreeMap<&str, &str> = live
        .iter()
        .map(|row| {
            (
                row.get_str("_id").unwrap(),
                row.get_str("sandbox_id").unwrap(),
            )
        })
        .collect();
    assert_eq!(live_joined, held);
    assert_eq!(held.len(), OPERATIONS * 3 / VARIANTS.len());
    let live_count = i64::try_from(live.len()).unwrap();
    assert_eq!(active_claims(&targets, CONSERVE_POOL).await, live_count);
    let guards = rows(&debts, doc! { "kind": "pool_claim_cleanup" }).await;
    let guard_states = debt_states(&guards);
    assert_eq!(guard_states.len(), OPERATIONS);
    for op in &operations {
        let expected = if op.variant.cleans_up() {
            (OutboxStatus::Pending.as_str(), None)
        } else {
            (
                OutboxStatus::Settled.as_str(),
                Some(POOL_CLAIM_ADOPTED_EVIDENCE),
            )
        };
        assert_eq!(
            guard_states[op.receipt.debt_key.as_str()],
            expected,
            "{op:?}"
        );
    }

    // Phase B drains every cleanup concurrently; each settlement is replayed once.
    let before_cleanup = redrives.load(Ordering::SeqCst);
    let cleanups: Vec<_> = operations
        .iter()
        .filter(|op| op.variant.cleans_up())
        .map(|op| (op.variant, op.sandbox_id.clone(), op.receipt.clone()))
        .collect();
    let drain = Arc::new(Barrier::new(cleanups.len() + 1));
    let mut drains = JoinSet::new();
    for (variant, sandbox_id, receipt) in cleanups {
        let (store, drain, redrives) = (store.clone(), drain.clone(), redrives.clone());
        drains.spawn(async move {
            drain.wait().await;
            let name =
                (variant != Variant::CrashBeforeKubernetes).then(|| format!("asbx-{sandbox_id}"));
            let token = claim_cleanup(&store, &receipt, &sandbox_id, name.as_deref()).await;
            let k8s_claim = crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(
                &receipt.claim_name,
            );
            let evidence = format!("k8s-claim-absent:{k8s_claim}:uid:absent-{sandbox_id}");
            let settle = || {
                store.outbox().settle_pool_claim_cleanup_tx(
                    &token,
                    &receipt.claim_key,
                    &evidence,
                    now_ms(),
                )
            };
            let settled = redrive(&redrives, settle).await.unwrap();
            let replayed = redrive(&redrives, settle).await.unwrap();
            (receipt.claim_key, settled, replayed)
        });
    }
    drain.wait().await;
    while let Some(joined) = drains.join_next().await {
        let (claim_key, settled, replayed) = joined.expect("drain task must not panic");
        let applied = PoolClaimSettlement {
            disposition: WriteDisposition::Applied(OutboxStatus::Settled),
            decremented_pool_id: Some(CONSERVE_POOL.into()),
            deferred_for_finality: false,
        };
        assert_eq!(settled, applied, "{claim_key}");
        let superseded = PoolClaimSettlement {
            disposition: WriteDisposition::Superseded,
            decremented_pool_id: None,
            deferred_for_finality: false,
        };
        assert_eq!(replayed, superseded, "{claim_key}: replayed settlement");
        let op = operations
            .iter_mut()
            .find(|op| op.receipt.claim_key == claim_key)
            .expect("drained claim belongs to one operation");
        op.decrements += 1;
        op.store_calls += 3;
    }
    done.store(true, Ordering::SeqCst);
    let samples = observer.await.unwrap();
    assert_eq!(
        redrives.load(Ordering::SeqCst),
        before_cleanup,
        "settling distinct Claims on one local pool must not require caller retries"
    );

    // Census and per-claim exactly-once counting.
    let mut roster = BTreeMap::new();
    for op in &operations {
        *roster.entry(op.variant).or_insert(0_usize) += 1;
        assert_eq!((op.increments, op.decrements), (1, 1), "{op:?}");
    }
    let per_variant = OPERATIONS / VARIANTS.len();
    let expected_roster: BTreeMap<_, _> = VARIANTS.iter().map(|&v| (v, per_variant)).collect();
    assert_eq!(roster, expected_roster);
    assert_eq!(roster.values().sum::<usize>(), OPERATIONS);
    let increments: u32 = operations.iter().map(|op| op.increments).sum();
    let decrements: u32 = operations.iter().map(|op| op.decrements).sum();
    assert_eq!((increments, decrements), (100, 100));

    // Never underflowed or exceeded the operation count while the operations ran.
    let ceiling = i64::try_from(OPERATIONS).unwrap();
    assert!(!samples.is_empty());
    assert!(
        samples.iter().all(|claims| (0..=ceiling).contains(claims)),
        "{samples:?}"
    );

    // Terminal majority reads: zero claims, no surviving lease, every debt settled once.
    assert_eq!(active_claims(&targets, CONSERVE_POOL).await, 0);
    assert!(rows(&leases, doc! { "pool_id": CONSERVE_POOL })
        .await
        .is_empty());
    let settled = rows(&debts, doc! { "kind": "pool_claim_cleanup" }).await;
    let settled_states = debt_states(&settled);
    assert_eq!(settled_states.len(), OPERATIONS);
    for op in &operations {
        assert!(rows(&leases, doc! { "_id": &op.receipt.claim_key })
            .await
            .is_empty());
        let evidence = if op.variant.cleans_up() {
            format!(
                "k8s-claim-absent:{}:uid:absent-{}",
                op.receipt.claim_name, op.sandbox_id
            )
        } else {
            POOL_CLAIM_ADOPTED_EVIDENCE.to_owned()
        };
        let expected = ("settled", Some(evidence.as_str()));
        assert_eq!(
            settled_states[op.receipt.debt_key.as_str()],
            expected,
            "{op:?}"
        );
    }
    println!(
        "conservation: operations={} roster={roster:?} increments={increments} \
         decrements={decrements} store_calls={} redrives={} samples={} peak={:?}",
        operations.len(),
        operations.iter().map(|op| op.store_calls).sum::<u32>(),
        redrives.load(Ordering::SeqCst),
        samples.len(),
        samples.iter().max()
    );

    db.drop().await.unwrap();
}
