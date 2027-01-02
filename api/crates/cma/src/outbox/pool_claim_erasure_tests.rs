//! Live-MongoDB custody of foreground and prepared claims during account erasure and refill takeover.
//!
//! Account erasure never settles a `PoolClaimCleanup` debt itself. While the
//! user's claim is in flight, erasure waits on the owner settlement gate and
//! writes nothing. The outbox cleanup proves the claim absent and settles the
//! debt, its lease and its `active_claims` share in one transaction. Erasure then
//! removes the settled debt. System prepared-refill leases and guards stay
//! byte-identical throughout.

use std::{collections::BTreeMap, sync::Arc};

use cma_service_migrations::{atomic_lifecycle::OUTBOX_DEBTS, warm_pool_v2::POOL_CLAIM_LEASES};
use futures_util::TryStreamExt as _;
use layer2_core::{
    account_deletion::ErasureInventory,
    operation_keys::DeterministicKeyTree,
    sandbox::lifecycle::{ActiveOpLease, MajorOpKind},
    sandbox_shard_id,
    warm_pool::SYSTEM_WARM_POOL_OWNER_ID,
    OutboxStatus, SandboxId, SubjectId,
};
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;
use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    options::ReadConcern,
    Database,
};

use super::{open_migrated_db, seed_active_pool, standalone_wake, ScriptedCleanupPort};
use crate::{
    outbox::pool_claim_cleanup::{PoolClaimCleanupEffects, PoolClaimCleanupOutcome},
    sandbox::worker::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget},
    store::{
        account_erasure::{erase_records, Cursor, Target},
        commit_transaction,
        outbox_debts::{
            ClaimOutcome, DebtPayload, DebtWriter as _, GuardOutcome, OutboxDebtStore,
            PoolClaimCleanupPayload, WriteDisposition,
        },
        start_transaction,
        warm_pools_v2::{
            adapter_contract::AbortedClaimAbsence, ClaimGuardReceipt, MongoWarmPoolV2Store,
            Op1BClaimGuardInput, PreparedRefillGuardInput, WarmPoolV2Store as _,
        },
        CommitOutcome,
    },
};

const POOL: &str = "pool-erasure";
const USER: &str = "acct:erasure-claim-user";
const USER_SANDBOX: &str = "sbx-erasure-user-1";
const USER_SANDBOX_NAME: &str = "asbx-erasure-user-1";
const SYSTEM_SANDBOXES: [&str; 2] = ["prep-erasure-sys-1", "prep-erasure-sys-2"];
const ERASURE_NOW: &str = "2026-11-14T00:00:00Z";

/// Rows of one collection, read with majority read concern in `_id` order.
async fn majority_rows(db: &Database, collection: &str, filter: Document) -> Vec<Document> {
    db.collection::<Document>(collection)
        .find(filter)
        .sort(doc! {"_id": 1})
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

fn by_owner(owner: &str) -> Document {
    doc! {"owner_id": owner}
}

/// Row counts by `owner_id` across the whole collection.
async fn census(db: &Database, collection: &str) -> BTreeMap<String, u64> {
    let mut owners = BTreeMap::new();
    for row in majority_rows(db, collection, doc! {}).await {
        *owners
            .entry(row.get_str("owner_id").unwrap().to_owned())
            .or_insert(0) += 1;
    }
    owners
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

/// Evaluate the owner settlement gate that account erasure consults.
async fn owner_gate_closed(db: &Database, owner: &SubjectId) -> bool {
    let mut tx = db.client().start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    let closed = OutboxDebtStore::new(db)
        .settled_for_owner(&mut tx, owner)
        .await
        .unwrap()
        .is_closed();
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    closed
}

async fn assert_system_identical(db: &Database, leases: &[Document], debts: &[Document]) {
    let system = || by_owner(SYSTEM_WARM_POOL_OWNER_ID);
    assert_eq!(majority_rows(db, POOL_CLAIM_LEASES, system()).await, leases);
    assert_eq!(majority_rows(db, OUTBOX_DEBTS, system()).await, debts);
}

/// The user's cold Create record before it claims a pool slot.
fn user_create(now: i64) -> OperationContext {
    let mut lease = ActiveOpLease::successor(
        None,
        format!("create:{USER_SANDBOX}"),
        MajorOpKind::ProvisionSandbox,
        "member-a".to_owned(),
        now,
    )
    .unwrap();
    lease.deadline_at_ms = now + 60_000;
    // Allocation requires a live operation lease. A heartbeat renews it in production.
    lease.lease_until_ms = now + 60_000;
    OperationContext {
        sandbox_id: SandboxId(USER_SANDBOX.to_owned()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: DeterministicKeyTree::runtime_allocation_name(USER_SANDBOX),
            claim: None,
            controller: None,
        },
    }
}

/// The Create fields checked by the allocation fence, including the plain dispatch marker.
fn create_fence_row(ctx: &OperationContext) -> Document {
    let generation = i64::try_from(ctx.runtime_generation).unwrap();
    doc! {
        "_id": ctx.sandbox_id.as_str(),
        "shard_id": i32::from(sandbox_shard_id(ctx.sandbox_id.as_str())),
        "owner": USER,
        "status": "provisioning",
        "op_lease": mongodb::bson::serialize_to_document(&ctx.lease).unwrap(),
        "owner_epoch": i64::try_from(ctx.owner_epoch).unwrap(),
        "runtime_generation": generation,
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).unwrap(),
        "op_create_allocation_dispatch": {
            "op_id": &ctx.lease.op_id,
            "origin_fence": i64::try_from(ctx.lease.originating_fence()).unwrap(),
            "allocation_id": DeterministicKeyTree::runtime_allocation_name(USER_SANDBOX),
            "runtime_generation": generation,
        },
    }
}

/// The user debt's validated envelope and strict `PoolClaimCleanup` payload.
fn assert_user_debt(row: &Document, receipt: &ClaimGuardReceipt, status: &str, name: Option<&str>) {
    for (field, value) in [
        ("_id", receipt.debt_key.as_str()),
        ("debt_key", receipt.debt_key.as_str()),
        ("kind", "pool_claim_cleanup"),
        ("status", status),
        ("owner_id", USER),
        ("sandbox_id", USER_SANDBOX),
        ("resource_kind", "sandbox"),
        ("resource_id", USER_SANDBOX),
        ("op_id", receipt.op_id.as_str()),
    ] {
        assert_eq!(row.get_str(field).unwrap(), value, "{field}");
    }
    assert_eq!(
        row.get_i64("op_fence").unwrap(),
        i64::try_from(receipt.op_fence).unwrap()
    );
    assert_eq!(
        row.get_i32("shard_id").unwrap(),
        i32::from(sandbox_shard_id(USER_SANDBOX))
    );
    let payload: PoolClaimCleanupPayload =
        deserialize_from_document(row.get_document("payload").unwrap().clone()).unwrap();
    assert_eq!(
        payload,
        PoolClaimCleanupPayload {
            claim_key: receipt.claim_key.clone(),
            pool_id: POOL.to_owned(),
            claim_name: receipt.claim_name.clone(),
            sandbox_id: USER_SANDBOX.to_owned(),
            is_prepared_refill: false,
            claim_uid: None,
            last_known_sandbox_name: name.map(str::to_owned),
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        }
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn account_erasure_drains_user_pool_claim_debt_and_keeps_system_leases_identical() {
    let (db, store) = open_migrated_db("wp2_erasure_pool_claim").await;
    let now = DateTime::now().timestamp_millis();
    seed_active_pool(&db, POOL, now).await;

    // Two system prepared-buffer refills hold leases and guards under the system owner.
    let mut system_keys = Vec::new();
    for (index, sandbox) in SYSTEM_SANDBOXES.into_iter().enumerate() {
        let receipt = store
            .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
                sandbox_id: SandboxId(sandbox.to_owned()),
                op_id: format!("refill-erasure-sys-{index}"),
                op_fence: 1,
                generation: 1,
                pool_id: POOL.into(),
                now_ms: now,
            })
            .await
            .unwrap();
        assert!(!receipt.replayed);
        system_keys.push((receipt.claim_key, receipt.debt_key, sandbox));
    }
    system_keys.sort();
    let system_claims = active_claims(&store).await;
    assert_eq!(system_claims, 2);
    let system_leases =
        majority_rows(&db, POOL_CLAIM_LEASES, by_owner(SYSTEM_WARM_POOL_OWNER_ID)).await;
    let system_debts = majority_rows(&db, OUTBOX_DEBTS, by_owner(SYSTEM_WARM_POOL_OWNER_ID)).await;
    assert_eq!(system_leases.len(), system_keys.len());
    for (lease, (claim_key, _, sandbox)) in system_leases.iter().zip(&system_keys) {
        assert_eq!(lease.get_str("_id").unwrap(), claim_key.as_str());
        assert_eq!(
            lease.get_str("owner_id").unwrap(),
            SYSTEM_WARM_POOL_OWNER_ID
        );
        assert_eq!(lease.get_str("pool_id").unwrap(), POOL);
        assert_eq!(lease.get_str("sandbox_id").unwrap(), *sandbox);
    }
    let mut system_debt_keys: Vec<_> = system_keys
        .iter()
        .map(|(_, debt_key, _)| debt_key.as_str())
        .collect();
    system_debt_keys.sort_unstable();
    let stored_debt_keys: Vec<_> = system_debts
        .iter()
        .map(|row| row.get_str("_id").unwrap())
        .collect();
    assert_eq!(stored_debt_keys, system_debt_keys);
    for debt in &system_debts {
        assert_eq!(debt.get_str("status").unwrap(), "guard_pending");
        assert_eq!(debt.get_str("kind").unwrap(), "pool_claim_cleanup");
    }

    // The user's executing Create claims from the same pool under its own guard (Txn-1).
    let user = SubjectId::new(USER);
    let ctx = user_create(now);
    db.collection::<Document>("sandboxes")
        .insert_one(create_fence_row(&ctx))
        .await
        .unwrap();
    let receipt = store
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx,
            owner_id: user.clone(),
            pool_id: POOL.into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap();
    assert!(!receipt.replayed);
    assert_eq!(receipt.pool_id, POOL);
    assert_eq!(active_claims(&store).await, system_claims + 1);

    // Observe the in-flight claim and its matching cleanup debt.
    let user_lease = majority_rows(&db, POOL_CLAIM_LEASES, by_owner(USER)).await;
    assert_eq!(
        user_lease,
        [doc! {
            "_id": &receipt.claim_key,
            "pool_id": POOL,
            "sandbox_id": USER_SANDBOX,
            "owner_id": USER,
            "claim_name": &receipt.claim_name,
            "op_id": &receipt.op_id,
            "op_fence": i64::try_from(receipt.op_fence).unwrap(),
            "created_at_ms": now,
        }]
    );
    let in_flight = majority_rows(&db, OUTBOX_DEBTS, by_owner(USER)).await;
    assert_eq!(in_flight.len(), 1);
    assert_user_debt(&in_flight[0], &receipt, "guard_pending", None);
    assert!(!owner_gate_closed(&db, &user).await);
    let in_flight_census = BTreeMap::from([
        (SYSTEM_WARM_POOL_OWNER_ID.to_owned(), 2_u64),
        (USER.to_owned(), 1),
    ]);
    assert_eq!(census(&db, OUTBOX_DEBTS).await, in_flight_census);
    assert_eq!(census(&db, POOL_CLAIM_LEASES).await, in_flight_census);

    // The fence row is only the projection Txn-1 reads, not a decodable Sandbox
    // aggregate. Remove it, as erasure removes a retired Sandbox before the debt
    // rank, so erasure meets this owner's claim custody records alone.
    let removed = db
        .collection::<Document>("sandboxes")
        .delete_one(doc! {"_id": USER_SANDBOX})
        .await
        .unwrap();
    assert_eq!(removed.deleted_count, 1);

    // Erasure waits on the unsettled user debt and changes nothing.
    let inventory = ErasureInventory::default();
    let target = Target {
        subject: &user,
        inventory: &inventory,
    };
    let blocked = erase_records(
        &db,
        std::slice::from_ref(&target),
        &mut Cursor::default(),
        ERASURE_NOW,
    )
    .await
    .unwrap();
    assert!(blocked.waiting && blocked.has_more, "{blocked:?}");
    assert!(
        blocked.deleted.is_empty() && blocked.redacted.is_empty(),
        "{blocked:?}"
    );
    assert_eq!(
        majority_rows(&db, OUTBOX_DEBTS, by_owner(USER)).await,
        in_flight
    );
    assert_eq!(
        majority_rows(&db, POOL_CLAIM_LEASES, by_owner(USER)).await,
        user_lease
    );
    assert_eq!(active_claims(&store).await, system_claims + 1);
    assert_system_identical(&db, &system_leases, &system_debts).await;

    // The Create aborts. Cleanup proves the claim absent, then settles the debt,
    // deletes the lease and returns the user's active_claims share in one transaction.
    assert_eq!(
        store
            .tx_activate_pool_claim_cleanup_on_abort(
                &receipt.debt_key,
                Some(USER_SANDBOX_NAME),
                now.saturating_sub(5_000)
            )
            .await
            .unwrap(),
        GuardOutcome::Applied(OutboxStatus::Pending)
    );
    assert!(!owner_gate_closed(&db, &user).await);
    let debts = OutboxDebtStore::new(&db);
    let row = debts
        .due_in(&[sandbox_shard_id(USER_SANDBOX)], now + 10_000, 32)
        .await
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.debt_key == receipt.debt_key)
        .expect("pending user PoolClaimCleanup candidate");
    let DebtPayload::PoolClaimCleanup(payload) = &row.payload else {
        panic!("expected PoolClaimCleanup payload");
    };
    let claim_now = DateTime::now().timestamp_millis();
    let ClaimOutcome::Claimed(mut claim) = debts
        .claim_in(&row, "member-a", claim_now, claim_now + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected claim");
    };
    let k8s_claim =
        crate::store::warm_pools_v2::layer3_bridge::normalize_k8s_claim_name(&receipt.claim_name);
    let evidence = format!("k8s-claim-absent:{k8s_claim}:uid:erasure-user");
    let (_router, wake) = standalone_wake("member-a");
    let port = Arc::new(ScriptedCleanupPort::new(vec![Ok(
        AbortedClaimAbsence::ConfirmedAbsent {
            evidence_id: evidence.clone(),
        },
    )]));
    let effects = PoolClaimCleanupEffects {
        adapter: port.clone(),
        wake,
    };
    let settled_at = claim_now + 1;
    assert_eq!(
        effects
            .execute(
                &debts,
                payload,
                row.origin.as_ref(),
                &mut claim,
                &|| true,
                settled_at
            )
            .await,
        PoolClaimCleanupOutcome::AlreadySettledInTx(WriteDisposition::Applied(
            OutboxStatus::Settled
        ))
    );
    assert_eq!(
        port.recorded_calls(),
        [(
            receipt.claim_name.clone(),
            receipt.claim_key.clone(),
            AbortedClaimCheckpoint {
                sandbox_name: Some(USER_SANDBOX_NAME.to_owned()),
                ..Default::default()
            }
        )]
    );
    let settled = majority_rows(&db, OUTBOX_DEBTS, by_owner(USER)).await;
    assert_eq!(settled.len(), 1);
    assert_user_debt(&settled[0], &receipt, "settled", Some(USER_SANDBOX_NAME));
    assert_eq!(
        settled[0].get_document("settlement").unwrap(),
        &doc! {"at_ms": settled_at, "evidence_id": &evidence}
    );
    assert_eq!(settled[0].get_i64("attempts").unwrap(), 1);
    assert!(!settled[0].contains_key("claim"));
    assert!(!settled[0].contains_key("last_error"));
    assert!(majority_rows(&db, POOL_CLAIM_LEASES, by_owner(USER))
        .await
        .is_empty());
    assert_eq!(active_claims(&store).await, system_claims);
    assert!(owner_gate_closed(&db, &user).await);
    assert_system_identical(&db, &system_leases, &system_debts).await;

    // Erasure resumes and removes exactly the settled user debt.
    let mut cursor = Cursor::default();
    let mut deleted = BTreeMap::new();
    let mut finished = false;
    for _ in 0..2000 {
        let batch = erase_records(&db, std::slice::from_ref(&target), &mut cursor, ERASURE_NOW)
            .await
            .unwrap();
        assert!(
            batch.discovered.is_empty() && batch.pending_key_ids.is_empty(),
            "{batch:?}"
        );
        assert!(batch.redacted.is_empty(), "{batch:?}");
        for (collection, count) in batch.deleted {
            *deleted.entry(collection).or_insert(0) += count;
        }
        if !batch.has_more {
            finished = true;
            break;
        }
    }
    assert!(
        finished,
        "erasure failed to finish within its bounded batch budget"
    );
    assert_eq!(deleted, BTreeMap::from([(OUTBOX_DEBTS.to_owned(), 1_u64)]));

    // The user's debt and lease are gone. The system leases, guards and their
    // active_claims contribution are exactly what they were before the user claimed.
    assert!(majority_rows(&db, OUTBOX_DEBTS, by_owner(USER))
        .await
        .is_empty());
    assert!(majority_rows(&db, POOL_CLAIM_LEASES, by_owner(USER))
        .await
        .is_empty());
    assert_eq!(active_claims(&store).await, system_claims);
    assert_eq!(system_claims, u64::try_from(system_leases.len()).unwrap());
    assert!(owner_gate_closed(&db, &user).await);
    assert_system_identical(&db, &system_leases, &system_debts).await;

    // Terminal census: only the system owner's two refill leases and guards remain.
    let system_only = BTreeMap::from([(SYSTEM_WARM_POOL_OWNER_ID.to_owned(), 2_u64)]);
    assert_eq!(census(&db, OUTBOX_DEBTS).await, system_only);
    assert_eq!(census(&db, POOL_CLAIM_LEASES).await, system_only);

    db.drop().await.unwrap();
}

/// The first refill's Claim reached the provider. The other creator stopped
/// immediately after Txn-1. Hold the observed Claim until the test races adoption.
struct RefillProvider {
    posted: ClaimGuardReceipt,
    unsent: ClaimGuardReceipt,
    present: std::sync::atomic::AtomicBool,
    checkpointed: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

#[async_trait::async_trait]
impl super::PoolClaimCleanupPort for RefillProvider {
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        name: &str,
        key: &str,
        checkpoint: &layer3_adapter::agent_sandbox::AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        let absence = format!("k8s-claim-absent:{name}");
        if key == self.unsent.claim_key {
            assert_eq!(name, self.unsent.claim_name);
            return Ok(AbortedClaimAbsence::ConfirmedAbsent {
                evidence_id: absence,
            });
        }
        assert_eq!(
            (name, key),
            (
                self.posted.claim_name.as_str(),
                self.posted.claim_key.as_str()
            )
        );
        if checkpoint.claim_uid.is_none() {
            return Ok(AbortedClaimAbsence::NeedsCheckpoint(
                layer3_adapter::agent_sandbox::AbortedClaimCheckpoint {
                    claim_uid: Some("fixture-claim-uid".into()),
                    ..Default::default()
                },
            ));
        }
        assert_eq!(checkpoint.claim_uid.as_deref(), Some("fixture-claim-uid"));
        self.checkpointed.notify_one();
        self.release.notified().await;
        assert!(self
            .present
            .swap(false, std::sync::atomic::Ordering::SeqCst));
        Ok(AbortedClaimAbsence::ConfirmedAbsent {
            evidence_id: format!("{absence}:uid:fixture-claim-uid"),
        })
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn successor_recovers_prepared_refills_only_after_creator_expiry() {
    use crate::{
        outbox::{
            authority::StoredHomeAuthority,
            home::HomeRelease,
            worker::{pass, OutboxDependencies},
        },
        sandbox::native_prepared::worker_v2::tests::test_routing,
        worker_supervision::Workers,
    };
    use layer2_core::agent_ownership::PROTOCOL_VERSION;
    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        hosted::InMemoryHostedBackend,
    };
    use tokio::time::Instant;

    let (db, base) = open_migrated_db("wp2_refill_custody").await;
    let now = DateTime::now().timestamp_millis();
    seed_active_pool(&db, POOL, now).await;
    let a = uuid::Uuid::new_v4().to_string();
    let b = uuid::Uuid::new_v4().to_string();
    let c = uuid::Uuid::new_v4().to_string();
    let members = db.collection::<Document>("cma_agent_manager_members");
    for member in [&a, &b, &c] {
        members.insert_one(doc! {
            "_id": member, "document_schema_version": 1_i64, "protocol": i64::from(PROTOCOL_VERSION),
            "draining": false, "relay_address": "http://fixture.invalid", "owned_agents": 0_i64,
            "max_owned_agents": 1_i64, "expires_at": DateTime::from_millis(now + 300_000),
        }).await.unwrap();
    }
    // Exercise Txn-1 on the real writer, including an untagged legacy guard.
    let admit = async |creator: Option<&str>, sid: &str| {
        base.clone()
            .with_refill_creator(creator)
            .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
                sandbox_id: SandboxId(sid.into()),
                op_id: format!("prepared-refill:{sid}"),
                op_fence: 1,
                generation: 1,
                pool_id: POOL.into(),
                now_ms: now - 120_000,
            })
            .await
            .unwrap()
    };
    let posted = admit(Some(&a), "prep-posted").await;
    let unsent = admit(Some(&c), "prep-unsent").await;
    let legacy = admit(None, "prep-legacy").await;
    let store_a = base.clone().with_refill_creator(Some(&a));
    let ctx = user_create(now);
    db.collection::<Document>("sandboxes")
        .insert_one(create_fence_row(&ctx))
        .await
        .unwrap();
    let user = store_a
        .tx_select_pool_and_guard_claim(&Op1BClaimGuardInput {
            ctx,
            owner_id: SubjectId::new(USER),
            pool_id: POOL.into(),
            allow_cold_fallback_activation: false,
            now_ms: now,
        })
        .await
        .unwrap();
    let debts = db.collection::<Document>(OUTBOX_DEBTS);
    let guards = majority_rows(&db, OUTBOX_DEBTS, doc! {}).await;
    let leases = majority_rows(&db, POOL_CLAIM_LEASES, doc! {}).await;
    assert_eq!(guards.len(), 4);
    assert_eq!(leases.len(), 4);
    let provider = Arc::new(RefillProvider {
        posted,
        unsent,
        present: true.into(),
        checkpointed: Default::default(),
        release: Default::default(),
    });
    let (_router, routing, wake) = test_routing(&b);
    let view = routing.snapshot(Instant::now()).unwrap();
    let deps = OutboxDependencies {
        store: base.outbox().clone(),
        routing,
        wake: Default::default(),
        retirement_wake: Default::default(),
        activity: Workers::new().get("outbox"),
        credentials: None,
        channels: None,
        home_release: HomeRelease::new(
            Arc::new(CodexAdapter::with_backend(
                InMemoryHostedBackend::default(),
                CodexSandboxSpec::default(),
            )),
            Arc::new(StoredHomeAuthority::new(base.outbox().clone())),
        ),
        pool_claim_cleanup: Some(PoolClaimCleanupEffects {
            adapter: provider.clone(),
            wake,
        }),
    };
    let (_stop, shutdown) = tokio::sync::watch::channel(false);
    let run = || async { pass(&deps, &view, &shutdown, false, true, &mut None).await };
    // Old guards remain byte-identical while A is live, draining, malformed or incompatible.
    for change in [
        doc! {"draining": false},
        doc! {"draining": true},
        doc! {"expires_at": DateTime::from_millis(now - 1), "relay_address": "bad relay"},
        doc! {"relay_address": "http://fixture.invalid", "protocol": i64::from(PROTOCOL_VERSION) + 1},
    ] {
        members
            .update_one(doc! {"_id": &a}, doc! {"$set": change})
            .await
            .unwrap();
        assert!(!run().await.unwrap());
        assert_eq!(majority_rows(&db, OUTBOX_DEBTS, doc! {}).await, guards);
        assert_eq!(majority_rows(&db, POOL_CLAIM_LEASES, doc! {}).await, leases);
    }
    members
        .update_one(
            doc! {"_id": &a},
            doc! {"$set": {"protocol": i64::from(PROTOCOL_VERSION)}},
        )
        .await
        .unwrap();
    let recovery = run();
    tokio::pin!(recovery);
    tokio::select! {
        result = &mut recovery => panic!("successor never cleaned the expired creator's Claim: {result:?}"),
        _ = provider.checkpointed.notified() => {}
    }
    for (receipt, creator) in [
        (&provider.posted, Some(a.as_str())),
        (&provider.unsent, Some(c.as_str())),
        (&legacy, None),
        (&user, None),
    ] {
        let row = guards
            .iter()
            .find(|r| r.get_str("_id").ok() == Some(receipt.debt_key.as_str()))
            .unwrap();
        assert_eq!(row.get_str("refill_creator").ok(), creator);
    }
    let claim = &provider.posted;
    assert!(matches!(
        store_a
            .tx_commit_prepared_adoption(&claim.claim_key, &claim.debt_key, now)
            .await,
        Err(crate::store::warm_pools_v2::WarmPoolV2StoreError::Outbox(
            crate::store::outbox_debts::WriterError::Superseded
        ))
    ));
    provider.release.notify_one();
    assert!(recovery.await.unwrap());
    assert_eq!(active_claims(&base).await, 3);
    // Recover the unsent Claim in its own pass. Both settlements decrement the same pool.
    members.delete_one(doc! {"_id": &c}).await.unwrap();
    assert!(run().await.unwrap());
    assert!(!run().await.unwrap());
    assert!(!provider.present.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(active_claims(&base).await, 2);
    for (receipt, expected) in [
        (&provider.posted, "settled"),
        (&provider.unsent, "settled"),
        (&legacy, "guard_pending"),
        (&user, "guard_pending"),
    ] {
        let row = debts
            .find_one(doc! {"_id": &receipt.debt_key})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), expected);
        if expected == "guard_pending" {
            assert!(guards.contains(&row));
        } else {
            let mut evidence = format!("k8s-claim-absent:{}", receipt.claim_name);
            if receipt == &provider.posted {
                evidence.push_str(":uid:fixture-claim-uid");
            }
            assert_eq!(
                row.get_document("settlement")
                    .unwrap()
                    .get_str("evidence_id")
                    .unwrap(),
                evidence
            );
        }
        let count = db
            .collection::<Document>(POOL_CLAIM_LEASES)
            .count_documents(doc! {"_id": &receipt.claim_key})
            .await
            .unwrap();
        assert_eq!(count, u64::from(expected == "guard_pending"));
    }
    db.drop().await.unwrap();
}
