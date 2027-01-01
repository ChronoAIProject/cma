//! Application authority for the retained checkpoint transaction and archive hold.

use cma_core_store::checkpoint_objects::tombstones::{
    checkpoint_tombstone_index, due_checkpoint_tombstone_rows, read as read_checkpoint_tombstone,
    retry_checkpoint_tombstone, settle_checkpoint_tombstone, CheckpointTombstoneIdentity,
    Tombstone,
};
use cma_core_store::checkpoint_tombstone::{
    checkpoint_tombstone_finalization_confirmed, checkpoint_tombstone_may_finalize,
    checkpoint_tombstone_reconciled,
};
use cma_core_store::CoreStore;
use layer2_core::StoreError;
use mongodb::bson::{doc, DateTime, Document};
use mongodb::options::ReadConcern;
use mongodb::Collection;

use super::model::ManifestDoc;
use super::{unavailable, AdapterResult, MongoCheckpointObjectStore};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};

// formal: no decision — Register the Core Store index through the existing startup recorder.
pub(super) async fn ensure_indexes(collection: &Collection<Document>) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(collection, [checkpoint_tombstone_index()])
        .await
        .map_err(|_| {
            StoreError::Unavailable("checkpoint cleanup tombstone indexes are not usable".into())
        })
}

// formal: blocked — Own the existing guarded transaction and use the exact retained key to reconcile an unknown result. | MongoDB driver | Core Store proves checkpoint_tombstone_reconciled. This function owns the transaction and reads the row again after an unknown commit. | store::checkpoint_objects::mongo_integration_tests::ambiguous_historical_purge_reconciles_the_exact_tombstone
pub(super) async fn retain(
    store: &MongoCheckpointObjectStore,
    manifest: &ManifestDoc,
    now: DateTime,
) -> AdapterResult<bool> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone admission failed"))?;
    start_transaction(&mut session)
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone admission failed"))?;
    let identity = CheckpointTombstoneIdentity {
        id: &manifest.id,
        object_key: &manifest.object_key,
        sandbox_id: &manifest.sandbox_id,
    };
    let core = CoreStore::new(store.client.database(&store.manifests.namespace().db));
    if !core
        .stage_checkpoint_tombstone(
            &store.manifests,
            &store.tombstones,
            identity,
            now,
            &mut session,
        )
        .await?
    {
        return Ok(false);
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => return Ok(true),
        CommitOutcome::Unknown(_) => (),
        _ => return Err(unavailable("checkpoint cleanup tombstone admission failed")),
    }
    let time = session.operation_time().ok_or_else(|| {
        unavailable("checkpoint cleanup tombstone commit has no reconciliation time")
    })?;
    let mut snapshot = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone reconciliation failed"))?;
    let retained = store
        .tombstones
        .find_one(doc! { "_id": &manifest.id })
        .read_concern(ReadConcern::snapshot())
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut snapshot)
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone reconciliation failed"))?
        .map(read_checkpoint_tombstone)
        .transpose()?;
    let absent = store
        .manifests
        .find_one(doc! { "_id": &manifest.id })
        .read_concern(ReadConcern::snapshot())
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut snapshot)
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone reconciliation failed"))?
        .is_none();
    if checkpoint_tombstone_reconciled(
        absent,
        retained.as_ref().map(Tombstone::object_key),
        &manifest.object_key,
    ) {
        Ok(true)
    } else {
        Err(unavailable(
            "checkpoint cleanup tombstone admission is uncertain",
        ))
    }
}

// formal: blocked — Gate object deletion on the actual archive read and settle only a confirmed fence. | MongoDB driver and object storage | Core Store proves checkpoint_tombstone_may_finalize. This function reads the archive hold and confirms the deletion fence before the call. | store::checkpoint_objects::mongo_integration_tests::deletion_fence_tests::due_tombstone_checks_archive_hold_before_finalizing_object
pub(super) async fn cleanup_due(
    store: &MongoCheckpointObjectStore,
    now: DateTime,
) -> AdapterResult<usize> {
    let documents = due_checkpoint_tombstone_rows(&store.tombstones, now).await?;
    let mut completed = 0;
    let mut error = None;
    for document in documents {
        let tombstone = read_checkpoint_tombstone(document)?;
        let hold = crate::store::retirement_archive::holds_checkpoint_key(
            &store.client.database(&store.manifests.namespace().db),
            tombstone.object_key(),
        )
        .await;
        if !checkpoint_tombstone_may_finalize(hold)
            .map_err(|_| unavailable("retirement archive authority is unavailable"))?
        {
            continue;
        }
        let result = store.objects.finalize_delete(tombstone.object_key()).await;
        if checkpoint_tombstone_finalization_confirmed(&result) {
            // Retain immutable identity for Channel history, and retire the indexed retry.
            completed += settle_checkpoint_tombstone(&store.tombstones, &tombstone, now).await?;
            continue;
        }
        // Back off both successful absence checks and failures. Ownership never expires.
        retry_checkpoint_tombstone(&store.tombstones, &tombstone, now).await?;
        match result {
            Ok(_) => completed += 1,
            Err(failure) => {
                error.get_or_insert(failure);
            }
        }
    }
    error.map_or(Ok(completed), Err)
}
