//! Delete external checkpoint objects between the stored steps of Core Store.
#![allow(dead_code)]

use cma_core_store::checkpoint_objects::purge::{
    cleanup_end, purged_manifest, CheckpointArchiveRows,
};
use cma_core_store::checkpoint_objects::purge_rules::CheckpointCleanupEnd;
use mongodb::bson::DateTime;

use super::model::{read_manifest, ManifestDoc};
use super::{AdapterResult, MongoCheckpointObjectStore};

pub(super) fn rows(store: &MongoCheckpointObjectStore) -> CheckpointArchiveRows<'_> {
    CheckpointArchiveRows {
        database: store.client.database(&store.sandboxes.namespace().db),
        manifests: &store.manifests,
        gates: &store.gates,
        tombstones: &store.tombstones,
        sandboxes: &store.sandboxes,
        read_sandbox: super::super::sandboxes::read_sandbox,
    }
}

pub(super) async fn purge_sandbox(
    store: &MongoCheckpointObjectStore,
    sandbox_id: &str,
) -> AdapterResult<()> {
    let rows = rows(store);
    for document in rows.begin_purge(sandbox_id).await? {
        let manifest = purged_manifest(document, sandbox_id)?;
        cleanup_one(store, &rows, &manifest, DateTime::now()).await?;
    }
    rows.finish_purge(sandbox_id).await
}

pub(super) async fn cleanup_due(
    store: &MongoCheckpointObjectStore,
    now: DateTime,
) -> AdapterResult<usize> {
    let rows = rows(store);
    let mut completed = 0;
    let mut error = None;
    for document in rows.due_cleanups(now).await? {
        let manifest = read_manifest(document)?;
        match cleanup_one(store, &rows, &manifest, now).await {
            Ok(true) => completed += 1,
            Ok(false) => (),
            Err(failure) => {
                error.get_or_insert(failure);
            }
        }
    }
    error.map_or(Ok(completed), Err)
}

async fn cleanup_one(
    store: &MongoCheckpointObjectStore,
    rows: &CheckpointArchiveRows<'_>,
    manifest: &ManifestDoc,
    now: DateTime,
) -> AdapterResult<bool> {
    if !rows.claim_cleanup(manifest).await? {
        return Ok(false);
    }
    let permanently_deleted = store.objects.finalize_delete(&manifest.object_key).await?;
    match cleanup_end(manifest, permanently_deleted) {
        CheckpointCleanupEnd::Remove => rows.remove_manifest(manifest).await,
        CheckpointCleanupEnd::Fence => {
            let retained = super::tombstones::retain(store, manifest, now).await?;
            rows.settle_fence(manifest, retained, permanently_deleted, now)
                .await
        }
    }
}
