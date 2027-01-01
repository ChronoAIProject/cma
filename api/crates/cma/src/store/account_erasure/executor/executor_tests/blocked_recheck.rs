use super::*;
use crate::store::account_deletions::{EVENTS, RECORDS};
use layer2_core::{
    account_deletion::{ErasureBlock, ErasureEventKind},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        SandboxStatus,
    },
};
use mongodb::bson::{Bson, DateTime};
use std::time::SystemTime;

fn before(seconds: u64) -> String {
    layer2_core::rfc3339_at(SystemTime::now() - Duration::from_secs(seconds))
}

async fn blocked(
    db: &Database,
    store: &MongoAccountDeletionStore,
    owner: &str,
    step: ErasureStep,
    reason: ErasureBlock,
    at: &str,
    checkpoint: Option<checkpoint::Checkpoint>,
) -> AccountDeletion {
    let requested = store
        .request(&SubjectId::new(owner), "request", at)
        .await
        .unwrap();
    db.collection::<Document>(RECORDS)
        .update_one(
            doc! {"_id": requested.id.as_str()},
            doc! {"$set": {"step": mongodb::bson::serialize_to_bson(&step).unwrap()}},
        )
        .await
        .unwrap();
    let mut receipt = store
        .claim_due("setup", at, Duration::from_secs(4 * 3600))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.id, requested.id);
    let revision = receipt.revision;
    let lease = receipt.work.lease.clone().unwrap();
    let event = receipt.block(lease.fence, at, reason).unwrap();
    store
        .commit(
            receipt.clone(),
            vec![event],
            revision,
            Some(&lease.token),
            checkpoint.map(|c| c.encode()),
        )
        .await
        .unwrap();
    receipt
}

async fn rearmed_count(db: &Database, receipt: &AccountDeletionId) -> u64 {
    db.collection::<Document>(EVENTS)
        .count_documents(doc! {"deletion_id": receipt.as_str(), "kind.kind": "rearmed"})
        .await
        .unwrap()
}

async fn progress_for(db: &Database, id: &AccountDeletionId) -> checkpoint::Checkpoint {
    let row = db
        .collection::<Document>(PROGRESS)
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    checkpoint::Checkpoint::decode(row.get_str("checkpoint").unwrap()).unwrap()
}

// Move the fixture's server-clock observation forward without skipping the
// worker's fresh drain setup or its live fence check on the next tick.
async fn expire_fixture_drain(db: &Database, id: &AccountDeletionId) {
    let mut progress = progress_for(db, id).await;
    assert!(!progress.cursor.billing_checked);
    assert!(!progress.cursor.drain_complete);
    let seconds = progress.cursor.drain_seconds.unwrap();
    let elapsed = i64::try_from(seconds).unwrap() * 1000;
    let deadline = DateTime::now().timestamp_millis() - 1_000;
    progress.cursor.drain_started = Some(DateTime::from_millis(deadline - elapsed));
    progress.cursor.drain_until = Some(DateTime::from_millis(deadline));
    db.collection::<Document>(PROGRESS)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"checkpoint": progress.encode().0}},
        )
        .await
        .unwrap();
}

// Test the next slow recheck of the same hold without a fifteen-minute sleep.
async fn age_hold(db: &Database, store: &MongoAccountDeletionStore, id: &AccountDeletionId) {
    let receipt = store.get(id).await.unwrap().unwrap();
    assert_eq!(receipt.status, AccountDeletionStatus::Blocked);
    db.collection::<Document>(EVENTS)
        .update_one(
            doc! {"_id": format!("{}:{:020}", id, receipt.event_seq)},
            doc! {"$set": {"at": before(3_600)}},
        )
        .await
        .unwrap();
    db.collection::<Document>(RECORDS)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"work.ready_at": before(1_800)}},
        )
        .await
        .unwrap();
    store.allow_next_recheck_scan().await;
}

#[test]
fn recheck_rebinds_the_scan_without_discarding_retained_profile_identities() {
    use super::super::super::progress;

    let subjects = BTreeSet::from([OWNER.to_owned()]);
    let options = Options {
        billing_enabled: false,
        allocation_rollups_enabled: None,
        agent_shared_observation: None,
        retain_legal_consents: false,
        sandbox_claims: false,
        sandbox_claim_operations: None,
        transaction_drain_minimum_secs: 60,
        drain_qualification: None,
    };
    let operations = progress::operations();
    let mut saved = checkpoint::Checkpoint::default();
    progress::prepare(&mut saved.cursor, subjects.clone(), options, &operations);
    saved.cursor.operation = operations.len() - 1;
    progress::bind(&mut saved.cursor, &operations);
    saved.cursor.billing_checked = true;
    saved.cursor.drain_complete = true;
    saved
        .cursor
        .retained_profile_owners
        .insert("retained-profile".into(), OWNER.into());

    saved.cursor.restart_for_recheck();
    progress::prepare(&mut saved.cursor, subjects, options, &operations);
    assert_eq!(saved.cursor.operation, 0);
    assert_eq!(
        saved
            .cursor
            .retained_profile_owners
            .get("retained-profile")
            .map(String::as_str),
        Some(OWNER)
    );
    assert!(!saved.cursor.billing_checked);
    assert!(!saved.cursor.drain_complete);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn billing_recheck_refreshes_an_already_checked_cursor_and_resumes() {
    let db = database().await;
    qualify(&db, DEPLOYMENT).await;
    let executor = executor(&db, Arc::default(), Arc::default()).await;
    let setup = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut saved = checkpoint::Checkpoint::default();
    saved.cursor.billing_checked = true;
    saved.cursor.drain_complete = true;
    saved.sandbox_ids = vec!["retained-sandbox".into()];
    saved.counts.insert("prior-page".into(), 3);
    let receipt = blocked(
        &db,
        &setup,
        OWNER,
        ErasureStep::EraseRecords,
        ErasureBlock::BillingSettlementPending,
        &before(3600),
        Some(saved.clone()),
    )
    .await;
    // The original bill is settled. A different owner-scoped row still holds.
    put(&db, "sandbox_billing_state", doc! {
        "_id": "second-bill", "owner_id": OWNER, "pending": {"request_id": "pending"}, "windows": [],
    }).await;

    let store = MongoAccountDeletionStore::from_database(&db);
    let worker = worker(&store, executor, "replica-a");
    let resumed = tick_once(&worker, &store, &receipt.id).await;
    assert_eq!(
        (resumed.status, resumed.step),
        (AccountDeletionStatus::Running, ErasureStep::EraseRecords)
    );
    let fresh = progress_for(&db, &receipt.id).await;
    assert_eq!(fresh.sandbox_ids, saved.sandbox_ids);
    assert_eq!(fresh.counts, saved.counts);
    assert!(!fresh.cursor.billing_checked);
    expire_fixture_drain(&db, &receipt.id).await;
    let held = tick_once(&worker, &store, &receipt.id).await;
    assert_eq!(held.status, AccountDeletionStatus::Blocked);
    assert_eq!(held.step, ErasureStep::EraseRecords);
    assert_eq!(held.block, Some(ErasureBlock::BillingSettlementPending));
    assert_eq!(rearmed_count(&db, &receipt.id).await, 1);

    db.collection::<Document>("sandbox_billing_state")
        .update_one(
            doc! {"_id": "second-bill"},
            doc! {"$set": {"pending": Bson::Null}},
        )
        .await
        .unwrap();
    age_hold(&db, &store, &receipt.id).await;
    assert_eq!(
        tick_once(&worker, &store, &receipt.id).await.step,
        ErasureStep::EraseRecords
    );
    expire_fixture_drain(&db, &receipt.id).await;
    let progressed = drive(
        &worker,
        &store,
        &receipt.id,
        Duration::from_secs(25),
        |record| {
            record.step != ErasureStep::EraseRecords
                || record.status == AccountDeletionStatus::Blocked
        },
    )
    .await;
    assert_eq!(
        (progressed.status, progressed.step),
        (AccountDeletionStatus::Running, ErasureStep::EraseObjects)
    );
    assert_eq!(rearmed_count(&db, &receipt.id).await, 2);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn corrupt_record_stays_blocked_while_two_workers_race_for_one_due_bill() {
    let db = database().await;
    qualify(&db, DEPLOYMENT).await;
    let setup = MongoAccountDeletionStore::open(&db).await.unwrap();
    let corrupt = blocked(
        &db,
        &setup,
        OTHER,
        ErasureStep::EraseRecords,
        ErasureBlock::CorruptRecord {
            collection: "sandboxes".into(),
        },
        &before(7200),
        None,
    )
    .await;
    let bill = blocked(
        &db,
        &setup,
        OWNER,
        ErasureStep::EraseRecords,
        ErasureBlock::BillingSettlementPending,
        &before(3600),
        None,
    )
    .await;
    let store_a = MongoAccountDeletionStore::from_database(&db);
    let store_b = MongoAccountDeletionStore::from_database(&db);
    let a = worker(
        &store_a,
        executor(&db, Arc::default(), Arc::default()).await,
        "replica-a",
    );
    let b = worker(
        &store_b,
        executor(&db, Arc::default(), Arc::default()).await,
        "replica-b",
    );
    let (a, b) = tokio::join!(a.tick(), b.tick());
    a.unwrap();
    b.unwrap();
    assert_eq!(rearmed_count(&db, &bill.id).await, 1);
    assert_eq!(
        setup.get(&bill.id).await.unwrap().unwrap().step,
        ErasureStep::EraseRecords
    );
    assert_eq!(setup.get(&corrupt.id).await.unwrap().unwrap(), corrupt);
    assert_eq!(rearmed_count(&db, &corrupt.id).await, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_due_bill_is_rechecked_after_sixteen_still_held_retirements() {
    let db = database().await;
    qualify(&db, DEPLOYMENT).await;
    let setup = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut held = Vec::new();
    for index in 0..16 {
        held.push(
            blocked(
                &db,
                &setup,
                &format!("held-{index}"),
                ErasureStep::RetireSandboxes,
                ErasureBlock::SandboxRetirementFailed {
                    sandbox_id: format!("sbx_held_{index}"),
                },
                &before(7200),
                None,
            )
            .await,
        );
    }
    let bill = blocked(
        &db,
        &setup,
        OWNER,
        ErasureStep::EraseRecords,
        ErasureBlock::BillingSettlementPending,
        &before(3600),
        None,
    )
    .await;
    let store = MongoAccountDeletionStore::from_database(&db);
    let worker = worker(
        &store,
        executor(&db, Arc::default(), Arc::default()).await,
        "replica-a",
    );
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(bill.id.clone())
    );
    assert_eq!(rearmed_count(&db, &bill.id).await, 1);
    for old in held {
        let current = setup.get(&old.id).await.unwrap().unwrap();
        assert_eq!(
            (current.status, current.step, current.block),
            (old.status, old.step, old.block)
        );
        assert_eq!(current.event_seq, old.event_seq);
        assert!(current.work.ready_at > layer2_core::now_rfc3339());
    }
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_later_scan_reaches_the_due_bill_behind_sixty_four_unreadable_rows() {
    let db = database().await;
    qualify(&db, DEPLOYMENT).await;
    let setup = MongoAccountDeletionStore::open(&db).await.unwrap();
    let bill = blocked(
        &db,
        &setup,
        OWNER,
        ErasureStep::EraseRecords,
        ErasureBlock::BillingSettlementPending,
        &before(3600),
        None,
    )
    .await;
    db.collection::<Document>(RECORDS)
        .insert_many((0..64).map(|index| {
            doc! {
                "_id": format!("unreadable-{index:02}"),
                "subject_hash": format!("{index:064x}"),
                "status": "blocked",
                "work": {"ready_at": before(7200)},
                "block": {"kind": "billing_settlement_pending"},
            }
        }))
        .await
        .unwrap();
    let store = MongoAccountDeletionStore::from_database(&db);
    let worker = worker(
        &store,
        executor(&db, Arc::default(), Arc::default()).await,
        "replica-a",
    );
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(rearmed_count(&db, &bill.id).await, 0);
    store.allow_next_recheck_scan().await;
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(bill.id.clone())
    );
    assert_eq!(rearmed_count(&db, &bill.id).await, 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_recheck_waits_for_operator_recovery_and_observes_finality() {
    use layer2_core::sandbox::{SandboxRetirement, StoredSandboxRetirement};

    let db = database().await;
    let mongo = Arc::new(
        MongoSandboxStore::open(db.client(), db.name())
            .await
            .unwrap(),
    );
    let mut stopped = crate::store::sandbox_mongo_integration_tests::sandbox("sbx_recheck");
    stopped.owner = SubjectId::new(OWNER);
    let at = layer2_core::now_rfc3339();
    let lease = ActiveOpLease::successor(
        None,
        "retire-recheck".into(),
        MajorOpKind::RetireSandbox,
        "fixture-retire".into(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    stopped.begin_retirement(at.clone(), lease.clone()).unwrap();
    stopped.work.ready_at = "9999-12-31T23:59:59Z".into();
    stopped.work.lease = None;
    let mut row = crate::store::sandboxes::sandbox_document(&stopped, 0).unwrap();
    row.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(&lease).unwrap(),
    );
    assert!(crate::store::sandboxes::read_sandbox(&row)
        .unwrap()
        .retirement_retry_exhausted());
    put(&db, "sandboxes", row.clone()).await;
    let setup = MongoAccountDeletionStore::open(&db).await.unwrap();
    let receipt = blocked(
        &db,
        &setup,
        OWNER,
        ErasureStep::RetireSandboxes,
        ErasureBlock::SandboxRetirementFailed {
            sandbox_id: stopped.id.as_str().into(),
        },
        &before(3600),
        None,
    )
    .await;
    let store = MongoAccountDeletionStore::from_database(&db);
    let worker = worker(
        &store,
        executor(&db, Arc::default(), Arc::default()).await,
        "replica-a",
    );
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(rearmed_count(&db, &receipt.id).await, 0);
    let current = db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current, row);
    let operator = StoredSandboxRetirement::new(mongo);
    let recovered = operator
        .retire(&stopped.id, at, Some(stopped.revision))
        .await
        .unwrap();
    assert!(recovered.changed);
    assert!(!recovered.sandbox.retirement_retry_exhausted());
    age_hold(&db, &store, &receipt.id).await;
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(rearmed_count(&db, &receipt.id).await, 0);

    // Publish the fixture's final Sandbox row after the operator resumed it.
    db.collection::<Document>("sandboxes")
        .delete_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap();
    sandbox(&db, OTHER, stopped.id.as_str()).await;
    age_hold(&db, &store, &receipt.id).await;
    assert_eq!(worker.tick().await.unwrap(), ErasureTick::Idle);
    assert_eq!(rearmed_count(&db, &receipt.id).await, 0);
    db.collection::<Document>("sandboxes")
        .delete_one(doc! {"_id": stopped.id.as_str()})
        .await
        .unwrap();
    sandbox(&db, OWNER, stopped.id.as_str()).await;
    age_hold(&db, &store, &receipt.id).await;
    assert_eq!(
        worker.tick().await.unwrap(),
        ErasureTick::Committed(receipt.id.clone())
    );
    let advanced = store.get(&receipt.id).await.unwrap().unwrap();
    assert_eq!(
        (advanced.status, advanced.step),
        (AccountDeletionStatus::Running, ErasureStep::ReleaseHomes)
    );
    assert_eq!(rearmed_count(&db, &receipt.id).await, 1);
    db.drop().await.unwrap();
}
