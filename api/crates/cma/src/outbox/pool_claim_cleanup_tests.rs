//! Unit and live-MongoDB tests for claim cleanup, lease settlement, and owner isolation.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_service_migrations::{
    atomic_lifecycle::OUTBOX_DEBTS,
    warm_pool_v2::{POOL_CLAIM_LEASES, WARM_POOL_TARGETS_V2},
};
use futures_util::FutureExt as _;
use layer2_core::{
    agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, PROTOCOL_VERSION,
    },
    sandbox_shard_id,
    warm_pool::{
        pool_shard_id, PoolOpKind, PoolOpLease, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
        SYSTEM_WARM_POOL_OWNER_ID,
    },
    OutboxStatus, SandboxId, SubjectId,
};
use layer3_adapter::agent_sandbox::AbortedClaimCheckpoint;
use mongodb::{
    bson::{doc, Document},
    Client, Database,
};
use tokio::{sync::Notify, time::Instant};

use super::{PoolClaimCleanupEffects, PoolClaimCleanupOutcome, PoolClaimCleanupPort};
use crate::{
    agent_manager::{
        relay::{WakeAfterCommit, WorkKind},
        shard_router::{DispatchRouting, ShardRouter},
    },
    store::{
        commit_transaction,
        outbox_debts::{
            AttemptError, ClaimOutcome, DebtPayload, DebtResource, DebtWriter as _, Origin,
            OutboxDebtStore, PoolClaimCleanupPayload, WriteDisposition,
        },
        start_transaction,
        warm_pools_v2::{
            adapter_contract::AbortedClaimAbsence, documents::encode_target, MongoWarmPoolV2Store,
            PreparedRefillGuardInput, WarmPoolTargetDoc, WarmPoolV2Store as _,
        },
        CommitOutcome,
    },
};

struct ScriptedCleanupPort {
    responses: Mutex<Vec<layer3_adapter::Result<AbortedClaimAbsence>>>,
    calls: Mutex<Vec<(String, String, AbortedClaimCheckpoint)>>,
}

impl ScriptedCleanupPort {
    fn new(responses: Vec<layer3_adapter::Result<AbortedClaimAbsence>>) -> Self {
        Self {
            responses: Mutex::new(responses),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn recorded_calls(&self) -> Vec<(String, String, AbortedClaimCheckpoint)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl PoolClaimCleanupPort for ScriptedCleanupPort {
    async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        checkpoint: &AbortedClaimCheckpoint,
    ) -> layer3_adapter::Result<AbortedClaimAbsence> {
        self.calls.lock().unwrap().push((
            claim_name.to_owned(),
            expected_claim_key.to_owned(),
            checkpoint.clone(),
        ));
        let mut queue = self.responses.lock().unwrap();
        if queue.is_empty() {
            Ok(AbortedClaimAbsence::ConfirmedAbsent {
                evidence_id: "ev-default".into(),
            })
        } else {
            queue.remove(0)
        }
    }
}

fn standalone_wake(member: &str) -> (Arc<ShardRouter>, WakeAfterCommit) {
    let (router, routing) = DispatchRouting::standalone(member.into());
    let started = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member.into(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://fixture.invalid".into(),
                        expires_at_ms: 60_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: started,
                valid_until: started + Duration::from_secs(60),
            }),
            started,
        )
        .unwrap();
    let wake = WakeAfterCommit::with_lanes(
        routing,
        member.into(),
        std::array::from_fn(|_| Arc::new(Notify::new())),
    );
    (router, wake)
}

async fn open_migrated_db(prefix: &str) -> (Database, MongoWarmPoolV2Store) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI pointing at a replica set is required");
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("{prefix}_{}", uuid::Uuid::new_v4().simple()));
    crate::store::warm_pools_v2::migrate_test_db(&db).await;
    let store = MongoWarmPoolV2Store::new(&db, "fixture-deploy");
    (db, store)
}

async fn seed_active_pool(db: &Database, pool_id: &str, now_ms: i64) {
    let row = WarmPoolTargetDoc {
        target: WarmPoolTarget {
            pool_id: pool_id.to_owned(),
            shard_id: pool_shard_id(pool_id),
            lane_machine: false,
            mode: WarmPoolMode::LaneDefault,
            status: WarmPoolStatus::Active,
            isolation_profile_sha256: "a".repeat(64),
            target_replicas: 2,
            operator_replicas: None,
            active_claims: 0,
            release_seq: 1,
            retire_eligible_after_ms: None,
            last_detached_at_ms: now_ms,
            idle_ttl_ms: None,
            op_lease: Some(
                PoolOpLease::successor(
                    None,
                    format!("seed:{pool_id}"),
                    PoolOpKind::PrepareCandidate,
                    "member-a".into(),
                    now_ms,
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
        last_reconciled_at_ms: Some(now_ms),
        last_error: None,
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    };
    db.collection::<Document>(WARM_POOL_TARGETS_V2)
        .insert_one(encode_target(&row).unwrap())
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn guardrail_3_still_terminating_preserves_active_claims_until_confirmed_absent() {
    let (db, store) = open_migrated_db("wp2_outbox_guardrail3").await;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    seed_active_pool(&db, "pool-g3", now).await;

    let sandbox_id = SandboxId("prep-g3-1".into());
    let receipt = store
        .tx_select_pool_for_prepared_refill(&PreparedRefillGuardInput {
            sandbox_id: sandbox_id.clone(),
            op_id: "refill-g3-1".into(),
            op_fence: 1,
            generation: 1,
            pool_id: "pool-g3".into(),
            now_ms: now,
        })
        .await
        .unwrap();
    store
        .tx_activate_pool_claim_cleanup_on_abort(&receipt.debt_key, Some("asbx-g3-1"), now)
        .await
        .unwrap();

    let debts = OutboxDebtStore::new(&db);
    let bucket = sandbox_shard_id(sandbox_id.as_str());
    let row = debts
        .due_in(&[bucket], now + 10_000, 32)
        .await
        .unwrap()
        .into_iter()
        .find(|candidate| candidate.debt_key == receipt.debt_key)
        .expect("pending PoolClaimCleanup candidate");
    let DebtPayload::PoolClaimCleanup(payload) = &row.payload else {
        panic!("expected PoolClaimCleanup payload");
    };
    assert_eq!(
        payload.last_known_sandbox_name.as_deref(),
        Some("asbx-g3-1")
    );
    let name_only_checkpoint = AbortedClaimCheckpoint {
        sandbox_name: Some("asbx-g3-1".into()),
        ..Default::default()
    };
    assert_eq!(payload.checkpoint(), name_only_checkpoint);
    // FP4 reports the debt's origin: the operation and fence that guarded the claim.
    let origin = row
        .origin
        .as_ref()
        .expect("a guarded claim debt records its origin");
    assert_eq!(origin.op_id, receipt.op_id);
    assert_eq!(origin.op_fence, receipt.op_fence);
    assert_eq!(payload.claim_name, receipt.claim_name);

    let claim_now = mongodb::bson::DateTime::now().timestamp_millis();
    let ClaimOutcome::Claimed(mut claim) = debts
        .claim_in(&row, "member-a", claim_now, claim_now + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected claim");
    };

    let debts_raw = db.collection::<Document>(OUTBOX_DEBTS);
    let debt_filter = doc! { "_id": &receipt.debt_key };
    let pending_before = debts_raw
        .find_one(debt_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending_before.get_str("status").unwrap(), "pending");

    let (_router, wake) = standalone_wake("member-a");
    let warm_pool_notify = wake.lane_notify(WorkKind::WarmPool);
    let port = Arc::new(ScriptedCleanupPort::new(vec![
        Ok(AbortedClaimAbsence::StillTerminating),
        Ok(AbortedClaimAbsence::ConfirmedAbsent {
            evidence_id: "ev-absent-g3".into(),
        }),
    ]));
    let effects = PoolClaimCleanupEffects {
        adapter: port.clone(),
        wake,
    };

    // Attempt 1: StillTerminating -> MUST retry and MUST NOT touch active_claims or lease!
    let outcome1 = effects
        .execute(
            &debts,
            payload,
            row.origin.as_ref(),
            &mut claim,
            &|| true,
            claim_now + 1,
        )
        .await;
    assert_eq!(
        outcome1,
        PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable)
    );
    assert_eq!(
        store
            .get_target("pool-g3")
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        1
    );
    assert_eq!(
        db.collection::<Document>(POOL_CLAIM_LEASES)
            .count_documents(doc! { "_id": &receipt.claim_key })
            .await
            .unwrap(),
        1
    );
    assert!(warm_pool_notify.notified().now_or_never().is_none());
    assert_eq!(
        port.recorded_calls(),
        vec![(
            receipt.claim_name.clone(),
            receipt.claim_key.clone(),
            name_only_checkpoint.clone()
        )]
    );
    assert_eq!(
        debts_raw.find_one(debt_filter.clone()).await.unwrap(),
        Some(pending_before.clone())
    );

    let targets = db.collection::<Document>(WARM_POOL_TARGETS_V2);
    let updated_at_before = targets
        .find_one(doc! { "_id": "pool-g3" })
        .await
        .unwrap()
        .unwrap()
        .get_i64("updated_at_ms")
        .unwrap();

    let leases = db.collection::<Document>(POOL_CLAIM_LEASES);
    let lease_filter = doc! { "_id": &receipt.claim_key };
    let original_lease = leases
        .find_one(lease_filter.clone())
        .await
        .unwrap()
        .unwrap();
    targets
        .update_one(
            doc! { "_id": "pool-g3" },
            doc! { "$set": { "active_claims": 0_i64 } },
        )
        .await
        .unwrap();
    assert!(matches!(
        debts
            .settle_pool_claim_cleanup_tx(&claim, &receipt.claim_key, "ev-absent-g3", claim_now + 2)
            .await,
        Err(crate::store::outbox_debts::WriterError::Invalid(
            "warm pool target missing or active_claims underflow"
        ))
    ));
    assert_eq!(
        debts_raw.find_one(debt_filter).await.unwrap(),
        Some(pending_before)
    );
    assert_eq!(
        leases.find_one(lease_filter).await.unwrap(),
        Some(original_lease)
    );
    assert!(warm_pool_notify.notified().now_or_never().is_none());
    targets
        .update_one(
            doc! { "_id": "pool-g3" },
            doc! { "$set": { "active_claims": 1_i64 } },
        )
        .await
        .unwrap();

    // Attempt 2: ConfirmedAbsent -> atomically deletes lease, decrements active_claims to 0,
    // settles outbox debt, and pokes WorkKind::WarmPool!
    let outcome2 = effects
        .execute(
            &debts,
            payload,
            row.origin.as_ref(),
            &mut claim,
            &|| true,
            claim_now + 2,
        )
        .await;
    assert_eq!(
        outcome2,
        PoolClaimCleanupOutcome::AlreadySettledInTx(WriteDisposition::Applied(
            OutboxStatus::Settled
        ))
    );
    assert_eq!(
        store
            .get_target("pool-g3")
            .await
            .unwrap()
            .unwrap()
            .target
            .active_claims,
        0
    );
    assert_eq!(
        db.collection::<Document>(POOL_CLAIM_LEASES)
            .count_documents(doc! { "_id": &receipt.claim_key })
            .await
            .unwrap(),
        0
    );
    let settled_target = targets
        .find_one(doc! { "_id": "pool-g3" })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        settled_target.get_i64("last_detached_at_ms").unwrap(),
        claim_now + 2
    );
    assert_eq!(
        settled_target.get_i64("updated_at_ms").unwrap(),
        updated_at_before
    );
    assert!(warm_pool_notify.notified().now_or_never().is_some());
    let calls = port.recorded_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].1, receipt.claim_key);
    assert_eq!(calls[1].1, receipt.claim_key);
    assert_eq!(calls[1].2, name_only_checkpoint);

    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn d5_owner_settlement_blocks_on_user_pool_claim_cleanup_and_ignores_system_owner() {
    let (db, _store) = open_migrated_db("wp2_d5_pool_cleanup").await;
    let debts = OutboxDebtStore::new(&db);
    let now = mongodb::bson::DateTime::now().timestamp_millis();

    let user = SubjectId::new("acct:erasure-user");
    let sys_origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("prep-sys-1".into())),
        sandbox_id: SandboxId("prep-sys-1".into()),
        owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
        op_id: "refill-sys-1".into(),
        op_fence: 1,
        write_fence: 1,
    };
    let user_origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sbx-user-1".into())),
        sandbox_id: SandboxId("sbx-user-1".into()),
        owner_id: user.clone(),
        op_id: "create-user-1".into(),
        op_fence: 1,
        write_fence: 1,
    };

    // Insert an unsettled system prepared-refill PoolClaimCleanup row.
    let mut session = db.client().start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    debts
        .insert_pool_claim_guard(
            &mut session,
            &sys_origin,
            &PoolClaimCleanupPayload {
                claim_key: "1".repeat(64),
                pool_id: "pool-d5".into(),
                claim_name: "2".repeat(48),
                sandbox_id: "prep-sys-1".into(),
                is_prepared_refill: true,
                claim_uid: None,
                last_known_sandbox_name: None,
                last_known_sandbox_uid: None,
                last_known_pvc_uid: None,
            },
            now,
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));

    // Unsettled system claims do not block settlement for this user.
    let mut check_tx = db.client().start_session().await.unwrap();
    start_transaction(&mut check_tx).await.unwrap();
    assert!(debts
        .settled_for_owner(&mut check_tx, &user)
        .await
        .unwrap()
        .is_closed());
    assert!(matches!(
        commit_transaction(&mut check_tx).await,
        CommitOutcome::Committed
    ));

    // The user's own unsettled claim now blocks settlement.
    let mut user_tx = db.client().start_session().await.unwrap();
    start_transaction(&mut user_tx).await.unwrap();
    let (user_debt_key, _) = debts
        .insert_pool_claim_guard(
            &mut user_tx,
            &user_origin,
            &PoolClaimCleanupPayload {
                claim_key: "3".repeat(64),
                pool_id: "pool-d5".into(),
                claim_name: "4".repeat(48),
                sandbox_id: "sbx-user-1".into(),
                is_prepared_refill: false,
                claim_uid: None,
                last_known_sandbox_name: None,
                last_known_sandbox_uid: None,
                last_known_pvc_uid: None,
            },
            now,
        )
        .await
        .unwrap();
    assert!(matches!(
        commit_transaction(&mut user_tx).await,
        CommitOutcome::Committed
    ));

    let mut blocked_tx = db.client().start_session().await.unwrap();
    start_transaction(&mut blocked_tx).await.unwrap();
    assert!(!debts
        .settled_for_owner(&mut blocked_tx, &user)
        .await
        .unwrap()
        .is_closed());
    assert!(matches!(
        commit_transaction(&mut blocked_tx).await,
        CommitOutcome::Committed
    ));

    // Adoption settles the user's claim guard so settlement can proceed.
    let mut settle_tx = db.client().start_session().await.unwrap();
    start_transaction(&mut settle_tx).await.unwrap();
    debts
        .settle_pool_claim_guard_on_adopt(&mut settle_tx, &user_debt_key, now + 10)
        .await
        .unwrap();
    assert!(debts
        .settled_for_owner(&mut settle_tx, &user)
        .await
        .unwrap()
        .is_closed());
    assert!(matches!(
        commit_transaction(&mut settle_tx).await,
        CommitOutcome::Committed
    ));

    db.drop().await.unwrap();
}

#[path = "pool_claim_erasure_tests.rs"]
mod erasure;
