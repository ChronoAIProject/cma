//! Live-MongoDB 8.0.13 concurrency tests for Warm Pool v2 claim counting: a 50-task
//! same-claim adoption/cleanup race here and 100-operation `active_claims` conservation
//! in `conservation_tests`, sharing the re-drive, majority-read and outbox helpers below.

mod conservation_tests;

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use cma_am_mongo_primitives::{majority_collection, transactions::is_transient};
use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use futures_util::TryStreamExt as _;
use layer2_core::{
    sandbox_shard_id,
    warm_pool::{
        pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
    },
    OutboxStatus, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Collection, Database,
};
use tokio::{sync::Barrier, task::JoinSet};

use super::{
    insert_provisioning_sandbox, now_ms, open_migrated_test_db, profile_sha256,
    synthetic_detached_authority, synthetic_op_ctx,
};
use crate::store::{
    outbox_debts::{
        ClaimOutcome, ClaimToken, DebtPayload, GuardOutcome, PoolClaimSettlement, WriteDisposition,
        WriterError,
    },
    warm_pools_v2::{
        documents::encode_target, ClaimGuardReceipt, MongoWarmPoolV2Store, Op1BClaimGuardInput,
        WarmPoolTargetDoc, WarmPoolV2Store as _, WarmPoolV2StoreError,
    },
};

const IMAGE: &str = "example.invalid/runtime:v1";
const OWNER: &str = "acct:claim-race";
/// Re-drives of one call after known transaction aborts before its outcome is final.
const REDRIVE_LIMIT: u32 = 400;
const RACE_POOL: &str = "pool-race-concurrent";
const ADOPTERS: usize = 25;
const SETTLERS: usize = 25;

#[tokio::test]
async fn pool_and_outbox_share_local_writers_without_blocking_other_pools() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let store = crate::store::MongoSandboxStore::audit_handles(&client, "pool_writers");
    let pools = MongoWarmPoolV2Store::for_sandbox_store(&store, "fixture");
    let outbox = store.clone().outbox_debts();
    let held = pools.outbox().writes.lock_pool(RACE_POOL).await;
    assert!(tokio::time::timeout(
        Duration::from_millis(10),
        outbox.writes.lock_pool(RACE_POOL),
    )
    .await
    .is_err());
    drop(
        tokio::time::timeout(
            Duration::from_secs(1),
            outbox.writes.lock_pool("other-pool"),
        )
        .await
        .expect("different pools must progress independently"),
    );
    drop(held);
    drop(
        tokio::time::timeout(Duration::from_secs(1), outbox.writes.lock_pool(RACE_POOL))
            .await
            .expect("a cancelled waiter must release its turn"),
    );
}

async fn seed_active_pool(db: &Database, pool_id: &str, now: i64) {
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: pool_id.to_owned(),
            shard_id: pool_shard_id(pool_id),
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
            op_lease: Some(
                PoolOpLease::successor(
                    None,
                    format!("seed:{pool_id}"),
                    PoolOpKind::PrepareCandidate,
                    "member-a".into(),
                    now,
                )
                .unwrap(),
            ),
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

/// A transaction error whose abort is known, so the same idempotent call may run again.
trait KnownAbort {
    fn known_abort(&self) -> bool;
}

impl KnownAbort for WriterError {
    fn known_abort(&self) -> bool {
        matches!(self, WriterError::Mongo(error) if is_transient(error))
    }
}

impl KnownAbort for WarmPoolV2StoreError {
    fn known_abort(&self) -> bool {
        match self {
            WarmPoolV2StoreError::Mongo(error) => is_transient(error),
            WarmPoolV2StoreError::Outbox(error) => error.known_abort(),
            _ => false,
        }
    }
}

/// Run one store call, re-driving it after a known abort as its production caller does.
/// Every other outcome, success or typed refusal, is returned for exact assertion.
async fn redrive<T, E, F>(redrives: &AtomicU32, mut attempt: impl FnMut() -> F) -> Result<T, E>
where
    E: KnownAbort,
    F: Future<Output = Result<T, E>>,
{
    for pause_ms in (1..=REDRIVE_LIMIT).map(|count| 5 + u64::from(count % 8) * 5) {
        let result = attempt().await;
        if !matches!(&result, Err(error) if error.known_abort()) {
            return result;
        }
        redrives.fetch_add(1, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(pause_ms)).await;
    }
    attempt().await
}

/// The pool's committed `active_claims`, read at majority outside any transaction.
async fn active_claims(targets: &Collection<Document>, pool_id: &str) -> i64 {
    targets
        .find_one(doc! { "_id": pool_id })
        .await
        .unwrap()
        .expect("seeded warm pool target")
        .get_i64("active_claims")
        .unwrap()
}

async fn rows(collection: &Collection<Document>, filter: Document) -> Vec<Document> {
    collection
        .find(filter)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

/// Sample committed `active_claims` until `done`, with one final sample after it is set.
fn observe(
    targets: Collection<Document>,
    pool_id: &'static str,
    done: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<Vec<i64>> {
    tokio::spawn(async move {
        let mut samples = Vec::new();
        loop {
            let last = done.load(Ordering::SeqCst);
            samples.push(active_claims(&targets, pool_id).await);
            if last {
                return samples;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    })
}

/// Discover and claim the pending `PoolClaimCleanup` row as the outbox worker does.
async fn claim_cleanup(
    store: &MongoWarmPoolV2Store,
    receipt: &ClaimGuardReceipt,
    sandbox_id: &str,
    last_known_name: Option<&str>,
) -> ClaimToken {
    let row = store
        .outbox()
        .due_in(&[sandbox_shard_id(sandbox_id)], now_ms() + 10_000, 32)
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.debt_key == receipt.debt_key)
        .expect("pending PoolClaimCleanup row");
    let DebtPayload::PoolClaimCleanup(payload) = &row.payload else {
        panic!("expected PoolClaimCleanup payload");
    };
    assert_eq!(payload.claim_key, receipt.claim_key);
    assert_eq!(payload.last_known_sandbox_name.as_deref(), last_known_name);
    let claim_now = now_ms();
    let ClaimOutcome::Claimed(token) = store
        .outbox()
        .claim_in(&row, "member-drain", claim_now, claim_now + 600_000)
        .await
        .unwrap()
    else {
        panic!("expected to claim pending PoolClaimCleanup");
    };
    assert_eq!(token.debt_key, receipt.debt_key);
    token
}

#[derive(Debug)]
enum Contender {
    Adopt(Result<Option<String>, WarmPoolV2StoreError>),
    Settle {
        evidence: String,
        result: Result<PoolClaimSettlement, WriterError>,
    },
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn fifty_concurrent_tasks_race_one_claim_and_decrement_it_exactly_once() {
    let (db, store) = open_migrated_test_db("wp2_race_concurrent").await;
    let store = Arc::new(store);
    let targets = majority_collection::<Document>(&db, WARM_POOL_TARGETS_V2);
    let leases = majority_collection::<Document>(&db, POOL_CLAIM_LEASES);
    let now = now_ms();
    seed_active_pool(&db, RACE_POOL, now).await;
    let sandbox_id = "sbx-race-concurrent";
    let ctx = synthetic_op_ctx(sandbox_id, "create:race", "member-a", now, now + 600_000);
    insert_provisioning_sandbox(&db, &ctx, OWNER).await;
    let receipt = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx: ctx.clone(),
            owner_id: SubjectId::new(OWNER),
            pool_id: RACE_POOL.into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap();
    assert!(!receipt.replayed);

    // One initial claim and its matching lease.
    assert_eq!(active_claims(&targets, RACE_POOL).await, 1);
    let live = rows(&leases, doc! { "pool_id": RACE_POOL }).await;
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].get_str("_id").unwrap(), receipt.claim_key);
    assert_eq!(live[0].get_str("sandbox_id").unwrap(), sandbox_id);

    // The Create aborts after its Claim; the outbox worker claims the cleanup.
    let name = "asbx-race-concurrent";
    let activated = store
        .tx_activate_pool_claim_cleanup_on_abort(
            &receipt.debt_key,
            Some(name),
            now.saturating_sub(5_000),
        )
        .await
        .unwrap();
    assert_eq!(activated, GuardOutcome::Applied(OutboxStatus::Pending));
    // A waiter must recheck its claim after a successor takes custody.
    let stale = claim_cleanup(&store, &receipt, sandbox_id, Some(name)).await;
    let token = {
        let held = store.outbox().writes.lock_pool(RACE_POOL).await;
        let evidence = format!("k8s-claim-absent:{}:uid:stale", receipt.claim_name);
        let pending = store.outbox().settle_pool_claim_cleanup_tx(
            &stale,
            &receipt.claim_key,
            &evidence,
            now_ms(),
        );
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
        let expired = db
            .collection::<Document>(OUTBOX_DEBTS)
            .update_one(
                doc! {"_id":&stale.debt_key},
                doc! {"$set":{"claim.expires_at_ms":now_ms()-1}},
            )
            .await
            .unwrap();
        assert_eq!(expired.matched_count, 1);
        let successor = claim_cleanup(&store, &receipt, sandbox_id, Some(name)).await;
        assert!(successor.revision > stale.revision);
        drop(held);
        let outcome = pending.await.unwrap();
        assert_eq!(outcome.disposition, WriteDisposition::Superseded);
        assert!(outcome.decremented_pool_id.is_none());
        assert_eq!(active_claims(&targets, RACE_POOL).await, 1);
        assert_eq!(rows(&leases, doc! { "pool_id": RACE_POOL }).await, live);
        successor
    };

    // 25 Txn-2 adoptions and 25 cleanup settlements start together on the same claim key.
    let authority = synthetic_detached_authority(sandbox_id, RACE_POOL, &receipt.claim_name, IMAGE);
    let start = Arc::new(Barrier::new(ADOPTERS + SETTLERS + 1));
    let redrives = Arc::new(AtomicU32::new(0));
    let done = Arc::new(AtomicBool::new(false));
    let observer = observe(targets.clone(), RACE_POOL, done.clone());
    let mut contenders = JoinSet::new();
    for index in 0..ADOPTERS + SETTLERS {
        let (store, start, redrives) = (store.clone(), start.clone(), redrives.clone());
        let (receipt, ctx, authority) = (receipt.clone(), ctx.clone(), authority.clone());
        let token = token.clone();
        contenders.spawn(async move {
            start.wait().await;
            let (claim_key, debt_key) = (receipt.claim_key.as_str(), receipt.debt_key.as_str());
            if index < ADOPTERS {
                let adopt = || {
                    store.tx_commit_adoption_and_detach(claim_key, debt_key, &ctx, &authority, now)
                };
                return Contender::Adopt(redrive(&redrives, adopt).await);
            }
            let k8s_claim = crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(
                &receipt.claim_name,
            );
            let evidence = format!("k8s-claim-absent:{k8s_claim}:uid:race-settler-{index}");
            let settle = || {
                store
                    .outbox()
                    .settle_pool_claim_cleanup_tx(&token, claim_key, &evidence, now_ms())
            };
            let result = redrive(&redrives, settle).await;
            Contender::Settle { evidence, result }
        });
    }
    start.wait().await;
    let mut outcomes = Vec::new();
    while let Some(joined) = contenders.join_next().await {
        outcomes.push(joined.expect("contender task must not panic"));
    }
    done.store(true, Ordering::SeqCst);
    let samples = observer.await.unwrap();

    // Full census: one decrementing winner; every other outcome is an exact typed loss.
    let mut winners = Vec::new();
    let (mut settle_superseded, mut adopt_refused, mut adopt_noop) = (0, 0, 0);
    for outcome in &outcomes {
        match outcome {
            Contender::Settle {
                evidence,
                result: Ok(settled),
            } if settled.disposition == WriteDisposition::Applied(OutboxStatus::Settled) => {
                assert_eq!(settled.decremented_pool_id.as_deref(), Some(RACE_POOL));
                winners.push(evidence.as_str());
            }
            Contender::Settle {
                result: Ok(settled),
                ..
            } => {
                let superseded = PoolClaimSettlement {
                    disposition: WriteDisposition::Superseded,
                    decremented_pool_id: None,
                    deferred_for_finality: false,
                };
                assert_eq!(settled, &superseded);
                settle_superseded += 1;
            }
            // Adoption never owns an activated claim: refused before settlement commits,
            // and a lease-free no-op after it.
            Contender::Adopt(Err(WarmPoolV2StoreError::Outbox(WriterError::Superseded))) => {
                adopt_refused += 1;
            }
            Contender::Adopt(Ok(None)) => adopt_noop += 1,
            other => panic!("unexpected contender outcome: {other:?}"),
        }
    }
    assert_eq!(winners.len(), 1, "exactly one decrement: {outcomes:?}");
    assert_eq!(settle_superseded, SETTLERS - 1);
    assert_eq!(adopt_refused + adopt_noop, ADOPTERS);
    assert_eq!(
        winners.len() + settle_superseded + adopt_refused + adopt_noop,
        ADOPTERS + SETTLERS
    );

    // No observed value was negative or above the single claim, and it never rose again.
    assert!(!samples.is_empty());
    assert!(
        samples.iter().all(|claims| (0..=1).contains(claims)),
        "{samples:?}"
    );
    assert!(
        samples.windows(2).all(|pair| pair[0] >= pair[1]),
        "{samples:?}"
    );

    // Terminal majority reads: zero claims, no lease for the claim key, debt settled by the winner.
    assert_eq!(active_claims(&targets, RACE_POOL).await, 0);
    assert!(rows(&leases, doc! { "_id": &receipt.claim_key })
        .await
        .is_empty());
    assert!(rows(&leases, doc! { "pool_id": RACE_POOL })
        .await
        .is_empty());
    let debts = majority_collection::<Document>(&db, OUTBOX_DEBTS);
    let debt = rows(&debts, doc! { "_id": &receipt.debt_key }).await;
    assert_eq!(
        debt_states(&debt)[receipt.debt_key.as_str()],
        ("settled", Some(winners[0]))
    );
    println!(
        "same-claim race: contenders={} winners=1 settle_superseded={settle_superseded} \
         adopt_refused={adopt_refused} adopt_noop={adopt_noop} redrives={} samples={}",
        outcomes.len(),
        redrives.load(Ordering::SeqCst),
        samples.len()
    );

    db.drop().await.unwrap();
}

/// `_id -> (status, settlement evidence)` for `outbox_debts` rows.
fn debt_states(rows: &[Document]) -> BTreeMap<&str, (&str, Option<&str>)> {
    rows.iter()
        .map(|row| {
            let evidence = row
                .get_document("settlement")
                .ok()
                .and_then(|settlement| settlement.get_str("evidence_id").ok());
            (
                row.get_str("_id").unwrap(),
                (row.get_str("status").unwrap(), evidence),
            )
        })
        .collect()
}
