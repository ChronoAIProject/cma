use crate::store::outbox_debts::DebtOriginExt as _;
use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::{
    account_erasure::retirement_deferral::PurgeOutcome,
    outbox_debts::{DebtResource, Origin, PoolClaimCleanupPayload},
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    sandbox::{store::SandboxStore, Sandbox},
    warm_pool::SYSTEM_WARM_POOL_OWNER_ID,
    CompensationDebtKind,
};
use mongodb::bson::DateTime;

struct Fixture {
    db: Database,
    store: MongoSandboxStore,
    parent: Sandbox,
    claim_key: String,
    purge_after: String,
}

impl Fixture {
    async fn new() -> Self {
        let (db, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let mut tx = db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        crate::store::work_schema::floor::retain(&store, &mut tx)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();
        let member = store
            .seed_native_retirement_fixture("sbx_prepared_claim")
            .await;
        let now_ms = DateTime::now().timestamp_millis();
        let RetirementOutcome::Sealed(retirement) = store
            .seal_retirement(&RetireRequest {
                sandbox_id: &member.sandbox_id,
                owner: &member.owner,
                op_id: "retire-prepared",
                member: "retirement-worker",
                now_ms,
            })
            .await
            .unwrap()
        else {
            panic!("fixture retirement must seal")
        };
        let rows = db.collection::<Document>(OUTBOX_DEBTS);
        rows.update_many(doc!{"sandbox_id":member.sandbox_id.as_str(), "status":"pending"},
            doc!{"$set":{"status":"settled","settlement":{"at_ms":now_ms,"evidence_id":"fixture-retirement-finality"}}}
        ).await.unwrap();
        let target = RetireTarget {
            sandbox_id: &member.sandbox_id,
            owner: &member.owner,
            op_id: &retirement.op_id,
            write_fence: retirement.op_fence,
        };
        let RetirementPublication::Retired { purge_after } = store
            .publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap()
        else {
            panic!("fixture retirement must publish")
        };
        let parent = store
            .get_sandbox(&member.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let origin = Origin {
            resource: DebtResource::Sandbox(parent.id.clone()),
            sandbox_id: parent.id.clone(),
            owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
            op_id: format!("prepared-refill:{}", parent.id.as_str()),
            op_fence: 1,
            write_fence: 1,
        };
        let payload = PoolClaimCleanupPayload {
            claim_key: origin.key_tree().pool_claim_lease_key().to_string(),
            pool_id: "fixture-pool".into(),
            claim_name: "fixture-prepared-claim".into(),
            sandbox_id: parent.id.as_str().into(),
            is_prepared_refill: true,
            claim_uid: None,
            last_known_sandbox_name: None,
            last_known_sandbox_uid: None,
            last_known_pvc_uid: None,
        };
        tx.start_transaction().await.unwrap();
        let (claim_key, _) = store
            .outbox_debts()
            .insert_pool_claim_guard(&mut tx, &origin, &payload, now_ms)
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();
        Self {
            db,
            store,
            parent,
            claim_key,
            purge_after,
        }
    }

    async fn adopt(&self) -> Document {
        let mut tx = self.db.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        self.store
            .outbox_debts()
            .settle_pool_claim_guard_on_adopt(
                &mut tx,
                &self.claim_key,
                DateTime::now().timestamp_millis(),
            )
            .await
            .unwrap();
        tx.commit_transaction().await.unwrap();
        self.pool_receipt().await
    }

    async fn pool_receipt(&self) -> Document {
        self.db
            .collection::<Document>(OUTBOX_DEBTS)
            .find_one(doc! {"_id":&self.claim_key})
            .await
            .unwrap()
            .expect("pool retains the adoption receipt for refill replay")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_prepared_claim_allows_due_purge_only_after_adoption() {
    let f = Fixture::new().await;
    let purge = || {
        f.store
            .purge_sandbox_with_outcome(&f.parent.id, f.parent.revision, &f.purge_after)
    };
    assert_eq!(
        purge().await,
        Err(layer2_core::sandbox::SandboxStoreError::Conflict),
        "an unsettled system pool claim must retain the parent"
    );
    let adopted = f.adopt().await;
    let rows = f.db.collection::<Document>(OUTBOX_DEBTS);
    let key = doc! {"_id": &f.claim_key};
    for damage in [
        doc! {"payload.claim_key": "different-claim"},
        doc! {"payload.is_prepared_refill": false},
        doc! {"settlement.evidence_id": "unrelated-settlement"},
        doc! {"settlement.at_ms": "invalid"},
    ] {
        rows.update_one(key.clone(), doc! {"$set":damage})
            .await
            .unwrap();
        assert_eq!(
            purge().await,
            Err(layer2_core::sandbox::SandboxStoreError::Conflict),
            "a mismatched claim or malformed adoption receipt must retain the parent"
        );
        rows.replace_one(key.clone(), adopted.clone())
            .await
            .unwrap();
    }
    assert_eq!(
        purge().await,
        Ok(PurgeOutcome::Purged),
        "an adopted prepared Sandbox must purge after the retention deadline"
    );
    assert_eq!(f.pool_receipt().await, adopted);
    assert!(f.store.get_sandbox(&f.parent.id).await.unwrap().is_none());
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_prepared_claim_allows_the_same_erasure_receipt_to_complete() {
    let f = Fixture::new().await;
    qualify(&f.db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&f.db).await.unwrap();
    let key = "erase-prepared";
    let at = layer2_core::now_rfc3339();
    let request = || store.request(&f.parent.owner, key, &at);
    let id = request().await.unwrap().id;
    let effects = executor(&f.db, Arc::default(), Arc::default())
        .await
        .with_blobs(Some(Arc::new(Objects::default())))
        .with_gateway(Some(Arc::new(Gateway::default())));
    let worker = worker(&store, effects, "erasure-worker");
    drive(&worker, &store, &id, Duration::from_secs(10), |r| {
        r.step == ErasureStep::ReleaseHomes
    })
    .await;
    assert!(matches!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(_)
    ));
    assert_eq!(
        store.get(&id).await.unwrap().unwrap().step,
        ErasureStep::ReleaseHomes,
        "an unsettled system pool claim must hold the same erasure receipt"
    );
    let adopted = f.adopt().await;
    let resumed = request().await.unwrap();
    assert_eq!(resumed.id, id);
    // A pending pass becomes eligible after one second.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(matches!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(_)
    ));
    assert_eq!(
        store.get(&id).await.unwrap().unwrap().step,
        ErasureStep::EraseRecords,
        "the same receipt must advance after prepared adoption"
    );
    let completed = drive(&worker, &store, &id, Duration::from_secs(300), |r| {
        r.status != AccountDeletionStatus::Running
    })
    .await;
    assert_eq!(
        completed.status,
        AccountDeletionStatus::Completed,
        "{:?}",
        completed.block
    );
    assert_eq!(request().await.unwrap().id, id);
    assert!(f.store.get_sandbox(&f.parent.id).await.unwrap().is_none());
    assert_eq!(f.pool_receipt().await, adopted);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_prepared_claim_does_not_release_a_foreign_credential_watch() {
    let f = Fixture::new().await;
    let store = MongoAccountDeletionStore::open(&f.db).await.unwrap();
    let id = store
        .request(
            &f.parent.owner,
            "foreign-watch",
            &layer2_core::now_rfc3339(),
        )
        .await
        .unwrap()
        .id;
    let effects = executor(&f.db, Arc::default(), Arc::default()).await;
    let worker = worker(&store, effects, "erasure-worker");
    drive(&worker, &store, &id, Duration::from_secs(10), |r| {
        r.step == ErasureStep::ReleaseHomes
    })
    .await;
    let rows = f.db.collection::<Document>(OUTBOX_DEBTS);
    f.adopt().await;
    let kind = CompensationDebtKind::CredentialRevoke;
    let keys = layer2_core::DeterministicKeyTree::new(f.parent.id.as_str(), "foreign-mint", 41);
    let carrier = keys.compensation_debt_key(kind);
    let mint = keys.credential_issuance_key().to_string();
    let now = DateTime::now().timestamp_millis();
    rows.insert_one(doc!{
        "_id":&carrier,"debt_key":&carrier,"owner_id":"other-customer","kind":kind.as_str(),
        "sandbox_id":f.parent.id.as_str(),"resource_id":f.parent.id.as_str(),"resource_kind":"sandbox",
        "op_id":"foreign-mint","op_fence":41_i64,"shard_id":i32::from(layer2_core::sandbox_shard_id(f.parent.id.as_str())),
        "status":"settled","created_at_ms":now,"next_attempt_at_ms":now,"attempts":1_i64,
        "payload":{"targets":[{"kind":"mint","mint_op_id":&mint,"provider_identity":"a".repeat(64),"request_digest":"b".repeat(64)}]},
        "settlement":{"at_ms":now,"evidence_id":"fixture-empty-watch"},
        "late_mint_watch":{"status":"active","created_at_ms":now,"expires_at_ms":now+60000,"attempts":0_i64,
             "next_patrol_at_ms":now,"targets":[{"status":"active","mint_op_id":&mint,"provider_identity":"a".repeat(64),
             "request_digest":"b".repeat(64),"observed_key_ids":[],"revoked_key_ids":[]}]}
    }).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(f.parent.id.as_str());
    let watches = f
        .store
        .outbox_debts()
        .due_late_mint_watches_in(&[shard], now, 8)
        .await
        .unwrap();
    assert!(
        watches.iter().any(|watch| watch.debt_key == carrier),
        "fixture must carry work due for the late-Mint patrol"
    );
    assert!(matches!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(_)
    ));
    assert_eq!(
        store.get(&id).await.unwrap().unwrap().step,
        ErasureStep::ReleaseHomes,
        "a settled foreign credential with an active late-Mint watch must retain the parent"
    );
    assert!(present(&f.db, "sandboxes", f.parent.id.as_str()).await);
    assert!(rows.find_one(doc! {"_id":carrier}).await.unwrap().is_some());
    f.db.drop().await.unwrap();
}
