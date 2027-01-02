use super::{sandbox_claims::FIELD, tests::*, *};
use crate::store::{
    account_deletions::MongoAccountDeletionStore, channel_storage_retention,
    durability::majority_collection, ledger_collection_progress, sandbox_quarantine,
    MongoSandboxStore,
};
use layer2_core::{
    account_deletion::{AccountDeletion, AccountDeletionStore},
    sandbox::store::{
        ledger_collection::{LedgerCollectionStore, LedgerCollectorProgressV1},
        SandboxStore, SandboxStoreError, SandboxWorkerStore,
    },
    SandboxId,
};
use mongodb::bson::{doc, Bson, Document};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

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
    let collection = db.collection::<Document>("sandboxes");
    let original = collection
        .find_one(doc! {"_id": &id})
        .await
        .unwrap()
        .unwrap();
    for (field, value) in [
        ("owner", Bson::Array(vec![owner.as_str().into()])),
        ("record.status", Bson::Array(vec!["retired".into()])),
        ("record.work.lease", Bson::Array(vec![Bson::Null])),
        ("op_lease", Bson::Array(vec![Bson::Null])),
    ] {
        collection
            .update_one(doc! {"_id": &id}, doc! {"$set": {(field): value}})
            .bypass_document_validation(true)
            .await
            .unwrap();
        assert!(
            !sandbox_claims::confirm_page(&db, &mut contexts, Some(&operations))
                .await
                .unwrap(),
            "a changed {field} cannot publish a claim"
        );
        let changed = collection
            .find_one(doc! {"_id": &id})
            .await
            .unwrap()
            .unwrap();
        assert!(!changed.contains_key(FIELD));
        collection
            .replace_one(doc! {"_id": &id}, original.clone())
            .await
            .unwrap();
    }
    assert!(
        sandbox_claims::confirm_page(&db, &mut contexts, Some(&operations))
            .await
            .unwrap()
    );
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

async fn stored(db: &Database, id: &str) -> Document {
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap()
}

async fn change(db: &Database, id: &str, update: Document) {
    let sandboxes = db.collection::<Document>("sandboxes");
    let written = sandboxes.update_one(doc! {"_id": id}, update).await;
    assert_eq!(written.unwrap().modified_count, 1);
}

/// What the ledger, the archive and the Channel allocations each say about this Sandbox.
async fn holds(db: &Database, id: &str) -> [bool; 3] {
    let row = stored(db, id).await;
    let channel = channel_storage_retention::required(db, id, Some(&row), None);
    [
        ledger_collection_progress::retention_required(&row).unwrap(),
        sandbox_claims::archive_holds(&row),
        channel.await.unwrap(),
    ]
}

/// One hold keeps the erasure waiting, and nothing is written. Without it the erasure takes its claim.
async fn waits_for_one_hold(
    alone: [bool; 3],
    hold: impl AsyncFnOnce(&Database, &str),
    release: impl AsyncFnOnce(&Database, &str),
) {
    let db = database().await;
    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id.clone())]);
    let id = log(&db, "held").await;
    let inventory = ErasureInventory::default();
    let claim = async || {
        let target = Target {
            subject: &owner,
            inventory: &inventory,
        };
        let mut contexts = context::load_cohort(&db, &[target]).await.unwrap();
        sandbox_claims::confirm_page(&db, &mut contexts, Some(&operations)).await
    };

    hold(&db, &id).await;
    assert_eq!(holds(&db, &id).await, alone);
    let before = stored(&db, &id).await;
    match claim().await {
        Err(Error::Blocked(AttributedBlock {
            reason: ErasureBlock::RetirementArchiveHold { sandbox_id },
            ..
        })) => assert_eq!(sandbox_id, id),
        other => panic!("the hold was passed: {other:?}"),
    }
    assert_eq!(stored(&db, &id).await, before);

    release(&db, &id).await;
    assert_eq!(holds(&db, &id).await, [false; 3]);
    assert!(claim().await.unwrap());
    assert_eq!(
        stored(&db, &id).await.get_document(FIELD).unwrap(),
        &doc! {"deletion_id": deletion.id.as_str()}
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_ledger_hold_alone_keeps_the_erasure_waiting() {
    waits_for_one_hold(
        [true, false, false],
        async |db, id| {
            let store = MongoSandboxStore::open(db.client(), db.name())
                .await
                .unwrap();
            let id = SandboxId(id.into());
            let parent = store.get_sandbox(&id).await.unwrap().unwrap();
            store
                .retain_ledger_collection(&id, parent.revision, retention())
                .await
                .unwrap();
        },
        async |db, id| {
            let marker = doc! {(ledger_collection_progress::MARKER): ""};
            change(db, id, doc! {"$unset": marker}).await;
        },
    )
    .await;
}

/// Archive evidence without its gate is never read as a finished archive.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn an_archive_hold_alone_keeps_the_erasure_waiting() {
    use cma_core_store::retirement_archive::evidence::ADMITTED;

    waits_for_one_hold(
        [false, true, false],
        async |db, id| {
            change(db, id, doc! {"$set": {(ADMITTED): "a".repeat(64)}}).await;
        },
        async |db, id| {
            change(db, id, doc! {"$unset": {(ADMITTED): ""}}).await;
        },
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_channel_allocation_alone_keeps_the_erasure_waiting() {
    waits_for_one_hold(
        [false, false, true],
        async |db, id| {
            let admission = doc! {"sandbox_id": id};
            put(
                db,
                "bridge_allocations",
                doc! {"_id": "allocation", "sandbox_admission": admission},
            )
            .await;
        },
        async |db, _| {
            let allocations = db.collection::<Document>("bridge_allocations");
            let removed = allocations.delete_one(doc! {"_id": "allocation"}).await;
            assert_eq!(removed.unwrap().deleted_count, 1);
        },
    )
    .await;
}

/// A delete page keeps a Sandbox that is not retired, and a retired one while its archive holds.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_delete_page_keeps_an_open_sandbox_and_an_archive_hold() {
    use crate::store::{sandbox_mongo_integration_tests, sandboxes::sandbox_document};
    use cma_core_store::retirement_archive::evidence::ADMITTED;

    let db = database().await;
    let open = sandbox_mongo_integration_tests::sandbox("sbx_open");
    put(&db, "sandboxes", sandbox_document(&open, 0).unwrap()).await;
    sandbox(&db, "owner", "sbx_ended").await;
    let held = doc! {"$set": {(ADMITTED): "a".repeat(64)}};
    change(&db, "sbx_ended", held).await;
    for id in ["sbx_open", "sbx_ended"] {
        let before = stored(&db, id).await;
        let removed = sandbox_claims::erase_sandbox_page(&db, doc! {"_id": id}).await;
        assert_eq!(removed.unwrap(), 0);
        assert_eq!(stored(&db, id).await, before);
    }

    change(&db, "sbx_ended", doc! {"$unset": {(ADMITTED): ""}}).await;
    let removed = sandbox_claims::erase_sandbox_page(&db, doc! {"_id": "sbx_ended"}).await;
    assert_eq!(removed.unwrap(), 1);
    assert_eq!(count(&db, "sandboxes").await, 1);
    db.drop().await.unwrap();
}

/// Run an erasure with claims until it ends or a hold stops it.
async fn erase(
    db: &Database,
    owner: &SubjectId,
    operations: &BTreeMap<String, AccountDeletionId>,
) -> Result<BTreeMap<String, u64>, Error> {
    let mut inventory = ErasureInventory::default();
    let mut cursor = Cursor {
        test_drain_seconds: Some(0),
        ..Default::default()
    };
    let mut counts = BTreeMap::new();
    for _ in 0..2000 {
        let target = Target {
            subject: owner,
            inventory: &inventory,
        };
        let options = options(operations, true);
        let batch = erase_records_with_options(db, &[target], &mut cursor, NOW, options).await?;
        progress::acknowledge(&mut inventory, &batch, owner.as_str());
        for (collection, removed) in &batch.deleted {
            *counts.entry(collection.clone()).or_insert(0) += removed;
        }
        if !batch.has_more {
            return Ok(counts);
        }
    }
    panic!("the erasure did not end");
}

/// Without a retirement lease a runtime and an unreleased earlier Home each keep the row by
/// themselves. The erasure names the Sandbox before its claim and deletes nothing. The same row
/// without them is removed.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_delete_page_keeps_a_runtime_and_an_earlier_home_without_a_lease() {
    use crate::store::{sandbox_mongo_integration_tests, sandboxes::sandbox_document};
    use layer2_core::sandbox::{RuntimeBinding, SandboxHome, SandboxStatus, SandboxSupersededHome};
    use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

    let db = database().await;
    let mut ended = sandbox_mongo_integration_tests::sandbox("sbx_ended");
    ended.status = SandboxStatus::Retired;
    ended.retired_at = Some(NOW.into());
    ended.purge_after = Some(NOW.into());
    ended.credential.current = None;
    ended.credential.delivered = false;
    idle_fixture_sandbox(&mut ended);
    ended.lifecycle.runtime_generation_high_water = 1;
    let mut running = ended.clone();
    running.runtime = Some(RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-fixture".into(),
        runtime_version: "image-fixture".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    let policy = HomeVolumePolicy {
        mode: Default::default(),
        storage_class: "fixture-home".into(),
        capacity_gib: 64,
        template_name: "seed".into(),
        template_generation: "seed-generation".into(),
    };
    let mut home = SandboxHome::reserve(&ended.id, policy).unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "earlier-home".into(),
        storage_generation: "earlier-generation".into(),
    })
    .unwrap();
    let mut earlier = ended.clone();
    earlier.lifecycle.superseded_homes = vec![SandboxSupersededHome {
        restore_id: "restore-fixture".into(),
        home_identity: home.attachment().unwrap().identity().unwrap(),
        home: Box::new(home),
        source_generation: 1,
        superseded_at: NOW.into(),
    }];
    let mut released = earlier.clone();
    released.lifecycle.superseded_homes[0].home.released = true;

    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id)]);
    let page = doc! {"_id": "sbx_ended"};
    for (kept, removed) in [(running, ended), (earlier, released)] {
        put(&db, "users", doc! {"_id": owner.as_str()}).await;
        put(&db, "sandboxes", sandbox_document(&kept, 0).unwrap()).await;
        let before = stored(&db, "sbx_ended").await;
        match erase(&db, &owner, &operations).await {
            Err(Error::Blocked(AttributedBlock {
                reason: ErasureBlock::HomeNotFinal { sandbox_id },
                ..
            })) => assert_eq!(sandbox_id, "sbx_ended"),
            other => panic!("the remains were passed: {other:?}"),
        }
        assert_eq!(stored(&db, "sbx_ended").await, before);
        assert_eq!(count(&db, "users").await, 1);

        // The delete page keeps the row by itself as well.
        assert!(guards::retirement_lease(&before).unwrap().is_none());
        let removed_rows = sandbox_claims::erase_sandbox_page(&db, page.clone()).await;
        assert_eq!(removed_rows.unwrap(), 0);
        assert_eq!(stored(&db, "sbx_ended").await, before);

        let row = sandbox_document(&removed, 0).unwrap();
        let sandboxes = db.collection::<Document>("sandboxes");
        let replaced = sandboxes.replace_one(page.clone(), row).await.unwrap();
        assert_eq!(replaced.modified_count, 1);
        let counts = erase(&db, &owner, &operations).await.unwrap();
        for collection in ["sandboxes", "users"] {
            assert_eq!(counts.get(collection), Some(&1), "{collection}");
        }
    }
    db.drop().await.unwrap();
}

async fn corrupt_parent(db: &Database, id: &str) -> Document {
    let sandboxes = majority_collection::<Document>(db, "sandboxes");
    sandboxes
        .update_one(
            doc! {"_id": id},
            doc! {"$set": {"name": "inconsistent projection"}},
        )
        .await
        .unwrap();
    sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a disposable MongoDB replica set"]
async fn quarantine_wins_after_erasure_selects_first_child() {
    let (db, independent, at_claim, resume) = race_tests::intercepted("update", "sandboxes").await;
    let owner = SubjectId::new("owner");
    let deletion = account(&independent, &owner).await;
    let id = log(&independent, "quarantined").await;
    let quarantined = Arc::new(AtomicBool::new(false));
    let observed_quarantine = quarantined.clone();
    let task = tokio::spawn(async move {
        let operations = BTreeMap::from([(owner.as_str().into(), deletion.id)]);
        let mut inventory = ErasureInventory::default();
        let mut cursor = Cursor {
            test_drain_seconds: Some(0),
            ..Default::default()
        };
        for _ in 0..100 {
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
            if observed_quarantine.load(Ordering::Acquire) {
                return batch;
            }
            progress::acknowledge(&mut inventory, &batch, owner.as_str());
            assert!(batch.has_more);
            assert!(batch.deleted.is_empty());
        }
        panic!("erasure did not select the first child page");
    });
    tokio::time::timeout(Duration::from_secs(20), at_claim.notified())
        .await
        .unwrap();
    let sandboxes = majority_collection::<Document>(&independent, "sandboxes");
    let damaged = corrupt_parent(&independent, &id).await;
    assert!(!damaged.contains_key(FIELD));
    assert_eq!(
        sandbox_quarantine::retained(&sandboxes, damaged.clone())
            .await
            .unwrap(),
        None
    );
    let current = sandboxes
        .find_one(doc! {"_id": &id})
        .await
        .unwrap()
        .unwrap();
    assert!(sandbox_quarantine::contains(&current));
    assert_eq!(current.get("revision"), damaged.get("revision"));
    quarantined.store(true, Ordering::Release);
    resume.send(()).unwrap();
    let batch = task.await.unwrap();
    assert!(batch.has_more && batch.waiting && batch.deleted.is_empty());
    assert_eq!(count(&independent, "agent_log").await, 1);
    assert!(!sandboxes
        .find_one(doc! {"_id": &id})
        .await
        .unwrap()
        .unwrap()
        .contains_key(FIELD));
    independent.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn erasure_claim_wins_and_quarantine_defers_custody() {
    let db = database().await;
    let owner = SubjectId::new("owner");
    let deletion = account(&db, &owner).await;
    let operations = BTreeMap::from([(owner.as_str().into(), deletion.id.clone())]);
    let id = log(&db, "claimed").await;
    let mut contexts = context::load_cohort(
        &db,
        &[Target {
            subject: &owner,
            inventory: &ErasureInventory::default(),
        }],
    )
    .await
    .unwrap();
    assert!(
        sandbox_claims::confirm_page(&db, &mut contexts, Some(&operations))
            .await
            .unwrap()
    );
    let sandboxes = majority_collection::<Document>(&db, "sandboxes");
    let damaged = corrupt_parent(&db, &id).await;
    assert_eq!(
        damaged.get_document(FIELD).unwrap(),
        &doc! {"deletion_id": deletion.id.as_str()}
    );
    assert_eq!(
        sandbox_quarantine::retained(&sandboxes, damaged.clone())
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        sandboxes.find_one(doc! {"_id": &id}).await.unwrap(),
        Some(damaged)
    );
    assert_eq!(count(&db, "agent_log").await, 1);

    // A conflicting marker from an older writer must still hold the final
    // delete when the page has already confirmed the same operation claim.
    sandboxes
        .update_one(
            doc! {"_id": &id},
            doc! {"$set": {sandbox_quarantine::FIELD: "legacy-marker"}},
        )
        .await
        .unwrap();
    let filter = guards::sandbox_filter(&contexts, &[id.into()], NOW).unwrap();
    assert_eq!(
        sandboxes.delete_many(filter).await.unwrap().deleted_count,
        0
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn a_present_null_claim_waits_in_either_row_order_when_claims_are_off() {
    let db = database().await;
    let mut target = context::Context::default();
    target.subject = "fixture-owner".into();
    assert!(
        sandbox_claims::confirm_page(&db, std::slice::from_mut(&mut target), None)
            .await
            .unwrap()
    );
    for rows in [
        vec![doc! {FIELD: Bson::Null}, doc! {}],
        vec![doc! {}, doc! {FIELD: Bson::Null}],
    ] {
        target.sandboxes = rows;
        assert!(
            !sandbox_claims::confirm_page(&db, std::slice::from_mut(&mut target), None)
                .await
                .unwrap()
        );
        assert!(matches!(
            sandbox_claims::confirm_page(
                &db,
                std::slice::from_mut(&mut target),
                Some(&BTreeMap::new())
            )
            .await,
            Err(Error::Blocked(AttributedBlock {
                reason: ErasureBlock::OwnerAuthorityUnavailable,
                ..
            }))
        ));
    }
    db.drop().await.unwrap();
}
