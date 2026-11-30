use super::{sandbox_claims::FIELD, tests::*, *};
use crate::store::{account_deletions::MongoAccountDeletionStore, MongoSandboxStore};
use layer2_core::{
    account_deletion::{AccountDeletion, AccountDeletionStore},
    sandbox::store::{
        ledger_collection::{LedgerCollectionStore, LedgerCollectorProgressV1},
        SandboxStore, SandboxStoreError, SandboxWorkerStore,
    },
    SandboxId,
};
use mongodb::bson::{doc, Document};

fn options<'a>(
    operations: &'a BTreeMap<String, AccountDeletionId>,
    qualified: bool,
) -> Options<'a> {
    let drain = TransactionDrainQualification::fixture();
    let drain = if qualified {
        drain.with_sandbox_claims([3; 32]).unwrap()
    } else {
        drain
    };
    Options {
        billing_enabled: false,
        allocation_rollups_enabled: Some(false),
        agent_shared_observation: Some(false),
        retain_legal_consents: false,
        sandbox_claims: true,
        sandbox_claim_operations: Some(operations),
        transaction_drain_minimum_secs: 120,
        drain_qualification: Some(drain),
    }
}

async fn account(db: &Database, owner: &SubjectId) -> AccountDeletion {
    let store = MongoAccountDeletionStore::open(db).await.unwrap();
    let deletion = store
        .request(owner, "fixture-request-key", NOW)
        .await
        .unwrap();
    db.collection::<Document>("account_deletions")
        .update_one(
            doc! {"_id": deletion.id.as_str()},
            doc! {"$set": {"step": "erase_records"}},
        )
        .await
        .unwrap();
    deletion
}

async fn log(db: &Database, suffix: &str) -> String {
    let sandbox_id = format!("sbx_{suffix}");
    let agent_id = format!("agt_{suffix}");
    sandbox(db, "owner", &sandbox_id).await;
    put(
        db,
        "agents",
        doc! {"_id": &agent_id, "sandbox_id": &sandbox_id, "owner": "owner", "creation_key": suffix},
    )
    .await;
    put(db, "agent_log", doc! {"_id": suffix, "agent_id": &agent_id}).await;
    sandbox_id
}

fn retention() -> LedgerCollectorProgressV1 {
    LedgerCollectorProgressV1::new("a".repeat(64), 1, 7, "b".repeat(64), 10, 20).unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn sandbox_claim_fences_late_hold_and_purge_and_covers_inventory_expansion() {
    let db = database().await;
    let store = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id.clone())]);
    let first_id = log(&db, "first").await;
    let sandboxes = db.collection::<Document>("sandboxes");
    let mut cursor = Cursor {
        test_drain_seconds: Some(0),
        ..Default::default()
    };
    let mut inventory = ErasureInventory::default();
    let mut expanded = false;
    for _ in 0..2000 {
        let batch = erase_records_with_options(
            &db,
            &[Target {
                subject: &owner,
                inventory: &inventory,
            }],
            &mut cursor,
            NOW,
            options(&operations, true),
        )
        .await
        .unwrap();
        progress::acknowledge(&mut inventory, &batch, owner.as_str());
        if !expanded && batch.deleted.contains_key("agent_log") {
            let first = sandboxes
                .find_one(doc! {"_id": &first_id})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                first.get_document(FIELD).unwrap(),
                &doc! {"deletion_id": deletion.id.as_str()}
            );
            let id = SandboxId(first_id.clone());
            let parent = store.get_sandbox(&id).await.unwrap().unwrap();
            assert!(matches!(
                store
                    .retain_ledger_collection(&id, parent.revision, retention())
                    .await,
                Err(SandboxStoreError::Conflict)
            ));
            assert!(matches!(
                store.purge_sandbox(&id, parent.revision, NOW).await,
                Err(SandboxStoreError::Conflict)
            ));
            let second_id = log(&db, "second").await;
            inventory.sandboxes.push(second_id);
            cursor = serde_json::from_value(serde_json::to_value(&cursor).unwrap()).unwrap();
            expanded = true;
        } else if expanded && batch.deleted.contains_key("agent_log") {
            let second = sandboxes
                .find_one(doc! {"_id": "sbx_second"})
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                second.get_document(FIELD).unwrap(),
                &doc! {"deletion_id": deletion.id.as_str()}
            );
        }
        if !batch.has_more {
            break;
        }
    }
    assert!(expanded);
    assert_eq!(count(&db, "sandboxes").await, 0);
    assert_eq!(count(&db, "agent_log").await, 0);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn sandbox_claim_rollout_rejects_drained_cursor_and_hold_wins_stale_page() {
    let db = database().await;
    let store = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id)]);
    let id = SandboxId(log(&db, "held").await);
    let inventory = ErasureInventory::default();
    let target = Target {
        subject: &owner,
        inventory: &inventory,
    };
    let contexts = context::load_cohort(&db, std::slice::from_ref(&target))
        .await
        .unwrap();
    let logs = catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == "agent_log")
        .unwrap();
    let selected = batches::select(&db, logs, true, &contexts, None)
        .await
        .unwrap();
    assert_eq!(selected.len(), 1);
    let mut cursor = Cursor {
        drain_complete: true,
        ..Default::default()
    };
    let result = erase_records_with_options(
        &db,
        std::slice::from_ref(&target),
        &mut cursor,
        NOW,
        options(&operations, false),
    )
    .await;
    assert!(matches!(
        result,
        Err(Error::CohortBlocked(
            CohortBlock::SandboxClaimQualificationRequired
        ))
    ));
    assert_eq!(count(&db, "agent_log").await, 1);

    let parent = store.get_sandbox(&id).await.unwrap().unwrap();
    store
        .retain_ledger_collection(&id, parent.revision, retention())
        .await
        .unwrap();
    let mut stale = contexts;
    assert!(
        !sandbox_claims::confirm_page(&db, &mut stale, Some(&operations))
            .await
            .unwrap()
    );
    let mut fresh = context::load_cohort(&db, &[target]).await.unwrap();
    assert!(matches!(
        sandbox_claims::confirm_page(&db, &mut fresh, Some(&operations)).await,
        Err(Error::Blocked(AttributedBlock {
            reason: ErasureBlock::RetirementArchiveHold { .. },
            ..
        }))
    ));
    assert_eq!(count(&db, "agent_log").await, 1);
    assert_eq!(count(&db, "sandboxes").await, 1);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn sandbox_claim_parent_delete_rejects_replacement_and_stale_operation() {
    let db = database().await;
    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let id = log(&db, "replacement").await;
    let inventory = ErasureInventory::default();
    let mut contexts = context::load_cohort(
        &db,
        &[Target {
            subject: &owner,
            inventory: &inventory,
        }],
    )
    .await
    .unwrap();
    let stale_id = AccountDeletionId::generate();
    let stale = BTreeMap::from([(owner.as_str().into(), stale_id.clone())]);
    assert!(matches!(
        sandbox_claims::confirm_page(&db, &mut contexts, Some(&stale)).await,
        Err(Error::Blocked(AttributedBlock {
            reason: ErasureBlock::OwnerAuthorityUnavailable,
            ..
        }))
    ));
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id)]);
    assert!(
        sandbox_claims::confirm_page(&db, &mut contexts, Some(&operations))
            .await
            .unwrap()
    );
    let collection = db.collection::<Document>("sandboxes");
    collection
        .update_one(
            doc! {"_id": &id},
            doc! {"$set": {FIELD: {"deletion_id": stale_id.as_str()}}},
        )
        .await
        .unwrap();
    let filter = guards::sandbox_filter(&contexts, &[id.into()], NOW).unwrap();
    assert_eq!(
        collection.delete_many(filter).await.unwrap().deleted_count,
        0
    );
    assert_eq!(count(&db, "sandboxes").await, 1);
    db.drop().await.unwrap();
}
