use super::*;
use crate::store::account_erasure::sandbox_claims;
use crate::store::sandbox_usage::checkpoint_finalization;
use futures_util::TryStreamExt;
use layer2_core::{sandbox::SandboxWorkState, SandboxId};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_same_generation_lease_cannot_renew_or_checkpoint() {
    let (database, store, id) = fixture().await;
    let lease = CheckpointLease::claim(&store, &id, "expiry-fixture", 120)
        .await
        .unwrap()
        .unwrap();
    let captured = authority(&store, &id).await;
    let leases = checkpoint_lease::collection(&store);
    let filter = doc! {"_id": &id};
    let expired = leases
        .find_one_and_update(
            filter.clone(),
            doc! {"$set": {"lease_until": DateTime::from_millis(0)}},
        )
        .return_document(mongodb::options::ReturnDocument::After)
        .await
        .unwrap()
        .unwrap();
    let events = doc! {"sandbox_id": &id};
    let before = store
        .sandbox_usage_events
        .count_documents(events.clone())
        .await
        .unwrap();

    let checkpoint = store.checkpoint_claimed(&captured, &lease, 120).await;
    let renewal = lease.renew(&store).await;
    let after = store
        .sandbox_usage_events
        .count_documents(events)
        .await
        .unwrap();
    let lease_after = leases.find_one(filter).await.unwrap().unwrap();
    database.drop().await.unwrap();

    assert!(matches!(checkpoint, Err(SandboxStoreError::Conflict)));
    assert!(matches!(renewal, Err(SandboxStoreError::Conflict)));
    assert_eq!(after, before);
    assert_eq!(lease_after, expired);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn faster_lane_claims_after_its_interval_before_retained_due_time() {
    let (database, store, id) = fixture().await;
    CheckpointLease::claim(&store, &id, "retained-fixture", 300)
        .await
        .unwrap()
        .unwrap();
    let leases = checkpoint_lease::collection(&store);
    let filter = doc! {"_id": &id};
    let updated = leases
        .update_one(
            filter.clone(),
            vec![doc! {"$set": {
                "lease_until": DateTime::from_millis(0),
                "last_checkpoint_at": "$$NOW",
                "next_due_at": {"$add": ["$$NOW", 300_000_i64]},
            }}],
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let early_live = CheckpointLease::claim(&store, &id, "live-fixture", 120)
        .await
        .unwrap();

    // This window is due for the live lane and still 120 seconds from the retained deadline.
    let updated = leases
        .update_one(
            filter,
            vec![doc! {"$set": {
                "lease_until": DateTime::from_millis(0),
                "last_checkpoint_at": {"$subtract": ["$$NOW", 180_000_i64]},
                "next_due_at": {"$add": ["$$NOW", 120_000_i64]},
            }}],
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    let retained = CheckpointLease::claim(&store, &id, "retained-fixture", 300)
        .await
        .unwrap();
    let live = CheckpointLease::claim(&store, &id, "live-fixture", 120)
        .await
        .unwrap();
    database.drop().await.unwrap();

    assert!(early_live.is_none());
    assert!(retained.is_none());
    assert!(live.is_some());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn erasure_claimed_parent_cannot_initialize_checkpoint_lease() {
    let (database, store, id) = fixture().await;
    let filter = doc! {"_id": &id};
    let mut fields = Document::new();
    fields.insert(
        sandbox_claims::FIELD,
        doc! {"deletion_id": "checkpoint-erasure-fixture"},
    );
    let claimed_parent = store
        .sandboxes
        .find_one_and_update(filter.clone(), doc! {"$set": fields})
        .return_document(mongodb::options::ReturnDocument::After)
        .await
        .unwrap()
        .unwrap();

    let claim = CheckpointLease::claim(&store, &id, "erasure-fixture", 120)
        .await
        .unwrap();
    let lease = checkpoint_lease::collection(&store)
        .find_one(filter.clone())
        .await
        .unwrap();
    let parent_after = store.sandboxes.find_one(filter).await.unwrap().unwrap();
    database.drop().await.unwrap();

    assert!(claim.is_none());
    assert!(lease.is_none());
    assert_eq!(
        parent_after.get("runtime_usage_write_guard"),
        claimed_parent.get("runtime_usage_write_guard"),
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn terminal_audit_revisits_busy_candidate_before_advancing() {
    let (database, store, id) = fixture().await;
    let mut parent = store
        .get_sandbox(&SandboxId(id.clone()))
        .await
        .unwrap()
        .unwrap();
    parent.runtime = None;
    parent.status = SandboxStatus::Retired;
    parent.credential.delivered = false;
    parent.credential.current = None;
    parent.work = SandboxWorkState::settled(parent.updated_at.clone());
    parent.retired_at = Some(parent.updated_at.clone());
    parent.purge_after = Some(parent.updated_at.clone());
    parent.revision += 1;
    // Seed a terminal parent whose preceding writer left the usage revision behind.
    let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    let updated = store
        .sandboxes
        .update_one(doc! {"_id": &id}, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    CheckpointLease::claim(&store, &id, "busy-audit-fixture", 300)
        .await
        .unwrap()
        .unwrap();

    let audit = database.collection::<Document>(checkpoint_schema::AUDIT);
    let cursor = doc! {"_id": "terminal-audit-v1"};
    let hold = doc! {"_id": format!("hold:{id}")};
    checkpoint_finalization::recover(&store, "audit-fixture")
        .await
        .unwrap();
    let waiting = audit.find_one(cursor.clone()).await.unwrap().unwrap();
    let hold_while_busy = audit.find_one(hold.clone()).await.unwrap();

    let updated = checkpoint_lease::collection(&store)
        .update_one(
            doc! {"_id": &id},
            doc! {"$set": {"lease_until": DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    checkpoint_finalization::recover(&store, "audit-fixture")
        .await
        .unwrap();
    let settled = audit.find_one(cursor).await.unwrap().unwrap();
    let hold_after_retry = audit.find_one(hold).await.unwrap();
    database.drop().await.unwrap();

    assert!(!waiting.get_bool("complete").unwrap());
    assert_eq!(waiting.get_str("after").unwrap(), "");
    assert!(hold_while_busy.is_none());
    assert!(settled.get_bool("complete").unwrap());
    assert_eq!(settled.get_str("after").unwrap(), id.as_str());
    assert_eq!(
        hold_after_retry.unwrap().get_str("kind").unwrap(),
        "missing_finalization_evidence"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn checkpoint_schema_declares_due_index_in_key_order() {
    let (database, store, _) = fixture().await;
    let indexes: Vec<_> = checkpoint_lease::collection(&store)
        .list_indexes()
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    database.drop().await.unwrap();

    let due_index = indexes
        .into_iter()
        .find(|index| {
            index
                .options
                .as_ref()
                .and_then(|options| options.name.as_deref())
                == Some("usage_checkpoint_due_v1")
        })
        .expect("checkpoint schema declares the lease due index");
    assert_eq!(
        due_index.keys.into_iter().collect::<Vec<_>>(),
        doc! {"next_due_at": 1, "_id": 1}
            .into_iter()
            .collect::<Vec<_>>(),
    );
}
