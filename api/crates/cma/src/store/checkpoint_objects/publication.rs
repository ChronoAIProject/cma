use mongodb::bson::{doc, DateTime, Timestamp};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::model::{
    manifest_document, read_manifest, ArchiveIdentity, ArchiveState, ManifestDoc,
    SharedArchiveReceipt,
};
use super::{rejected, unavailable, AdapterResult, MongoCheckpointObjectStore};
use crate::store::sandbox_mongo::{
    commit_transaction, start_transaction, CommitOutcome, DOCUMENT_SCHEMA_VERSION,
};

async fn touch_gate(
    store: &MongoCheckpointObjectStore,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> AdapterResult<()> {
    let touched = store.gates.update_one(doc! { "_id": sandbox_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "retired": false, "channel_storage_retention": { "$exists": false } }, doc! { "$inc": { "serial": 1_i64 } })
        .session(session).await.map_err(|_| unavailable("checkpoint archive writer gate is unavailable"))?;
    if touched.matched_count == 1 {
        Ok(())
    } else {
        Err(rejected("checkpoint archive sandbox has been retired"))
    }
}

pub(super) async fn admit(
    store: &MongoCheckpointObjectStore,
    staged: &ManifestDoc,
) -> AdapterResult<()> {
    store.gates.update_one(doc! { "_id": &staged.sandbox_id }, doc! { "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION, "retired": false, "serial": 0_i64 } })
        .upsert(true).await.map_err(|_| unavailable("checkpoint archive gate initialization failed"))?;
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| unavailable("checkpoint archive admission is unavailable"))?;
    start_transaction(&mut session)
        .await
        .map_err(|_| unavailable("checkpoint archive admission is unavailable"))?;
    touch_gate(store, &staged.sandbox_id, &mut session).await?;
    if staged.snapshot_export.is_some()
        && store
            .tombstones
            .find_one(doc! { "_id": &staged.id })
            .session(&mut session)
            .await
            .map_err(|_| unavailable("checkpoint archive deletion fence is unavailable"))?
            .is_some()
    {
        return Err(rejected("snapshot export stage was deleted"));
    }
    store
        .manifests
        .insert_one(manifest_document(staged)?)
        .session(&mut session)
        .await
        .map_err(|_| unavailable("checkpoint archive admission failed"))?;
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => return Ok(()),
        CommitOutcome::Unknown(_) => (),
        _ => return Err(unavailable("checkpoint archive admission failed")),
    }
    let recorded = read_committed_stage(store, &staged.id, session.operation_time()).await?;
    if recorded.as_ref() == Some(staged) {
        Ok(())
    } else {
        Err(unavailable("checkpoint archive admission is uncertain"))
    }
}

pub(super) async fn publish(
    store: &MongoCheckpointObjectStore,
    staged: &ManifestDoc,
    identity: &ArchiveIdentity,
) -> AdapterResult<ManifestDoc> {
    publish_transaction(store, staged, identity, None).await
}

pub(super) async fn reuse(
    store: &MongoCheckpointObjectStore,
    staged: &ManifestDoc,
    identity: &ArchiveIdentity,
    winner: &ManifestDoc,
) -> AdapterResult<ManifestDoc> {
    publish_transaction(store, staged, identity, Some(&winner.id)).await
}

pub(super) async fn shared_receipt(
    store: &MongoCheckpointObjectStore,
    staged: &ManifestDoc,
    identity: &ArchiveIdentity,
) -> AdapterResult<Option<ManifestDoc>> {
    let Some(receipt) = store
        .manifests
        .find_one(doc! { "_id": SharedArchiveReceipt::id_for(staged) })
        .await
        .map_err(|_| unavailable("snapshot export receipt lookup failed"))?
        .map(SharedArchiveReceipt::read)
        .transpose()?
    else {
        return Ok(None);
    };
    if !receipt.accepts(staged, identity) {
        return Err(rejected("snapshot export stage has conflicting metadata"));
    }
    verify_active(store, &staged.sandbox_id).await?;
    let winner = store
        .manifests
        .find_one(doc! { "_id": &receipt.published_stage_id, "state": "published" })
        .await
        .map_err(|_| unavailable("snapshot export receipt archive lookup failed"))?
        .map(read_manifest)
        .transpose()?
        .ok_or_else(|| rejected("snapshot export receipt archive was deleted"))?;
    if !winner.matches(&staged.sandbox_id, identity) {
        return Err(unavailable("snapshot export receipt archive is corrupt"));
    }
    Ok(Some(winner))
}

pub(super) async fn verify_active(
    store: &MongoCheckpointObjectStore,
    sandbox_id: &str,
) -> AdapterResult<()> {
    let active = store.gates.find_one(doc! { "_id": sandbox_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "retired": false, "channel_storage_retention": { "$exists": false } }).await
        .map_err(|_| unavailable("checkpoint archive writer gate is unavailable"))?;
    if active.is_some() {
        Ok(())
    } else {
        Err(rejected("checkpoint archive sandbox has been retired"))
    }
}

pub(super) async fn verify_published(
    store: &MongoCheckpointObjectStore,
    stage: &ManifestDoc,
) -> AdapterResult<()> {
    let published = store
        .manifests
        .find_one(doc! { "_id": &stage.id, "state": "published" })
        .await
        .map_err(|_| unavailable("checkpoint archive publication lookup failed"))?;
    if published.is_none() {
        return Err(rejected("snapshot export receipt archive was deleted"));
    }
    verify_active(store, &stage.sandbox_id).await
}

async fn publish_transaction(
    store: &MongoCheckpointObjectStore,
    staged: &ManifestDoc,
    identity: &ArchiveIdentity,
    reuse_winner: Option<&str>,
) -> AdapterResult<ManifestDoc> {
    let mut session = store
        .client
        .start_session()
        .await
        .map_err(|_| unavailable("checkpoint archive publication is unavailable"))?;
    start_transaction(&mut session)
        .await
        .map_err(|_| unavailable("checkpoint archive publication is unavailable"))?;
    touch_gate(store, &staged.sandbox_id, &mut session).await?;
    let existing = store.manifests.find_one(doc! { "sandbox_id": &staged.sandbox_id, "object_reference": &staged.object_reference, "state": "published" })
        .session(&mut session).await.map_err(|_| unavailable("checkpoint archive publication lookup failed"))?.map(read_manifest).transpose()?;
    if existing
        .as_ref()
        .is_some_and(|winner| !winner.matches(&staged.sandbox_id, identity))
    {
        return Err(rejected(
            "checkpoint archive reference has conflicting metadata",
        ));
    }
    if reuse_winner.is_some_and(|id| existing.as_ref().is_none_or(|winner| winner.id != id)) {
        return Err(unavailable("checkpoint archive reuse target changed"));
    }
    // A matching retry can observe the original publish already committed.
    if let Some(winner) = existing.as_ref().filter(|winner| winner.id == staged.id) {
        if winner.snapshot_export == staged.snapshot_export
            && winner.object_key == staged.object_key
        {
            return Ok(winner.clone());
        }
        return Err(rejected("snapshot export stage has conflicting metadata"));
    }
    let receipt = existing.as_ref().and_then(|winner| {
        staged
            .snapshot_export
            .map(|origin| SharedArchiveReceipt::new(staged, origin, winner))
    });
    let mut final_stage = staged.clone();
    final_stage.state = if existing.is_some() {
        ArchiveState::Deleting
    } else {
        ArchiveState::Published
    };
    if reuse_winner.is_none() {
        final_stage.upload_confirmed = true;
        final_stage.cleanup_after = DateTime::now();
    }
    let mut stage_filter = doc! { "_id": &staged.id, "state": "uploading" };
    if staged.snapshot_export.is_some() {
        // A resumed transfer keeps the original deadline. A concurrently
        // expired capture cannot publish even if its bytes reached storage.
        stage_filter.insert(
            "cleanup_after",
            doc! { "$eq": staged.cleanup_after, "$gt": DateTime::now() },
        );
    }
    let final_document = manifest_document(&final_stage)?;
    let changed = store
        .manifests
        .replace_one(stage_filter, final_document)
        .session(&mut session)
        .await
        .map_err(|_| unavailable("checkpoint archive publication failed"))?;
    if changed.matched_count != 1 {
        return Err(rejected(
            "checkpoint archive upload is no longer publishable",
        ));
    }
    if let Some(receipt) = &receipt {
        store
            .manifests
            .insert_one(receipt.document()?)
            .session(&mut session)
            .await
            .map_err(|_| unavailable("snapshot export receipt admission failed"))?;
    }
    let winner = existing.unwrap_or_else(|| final_stage.clone());
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(winner),
        CommitOutcome::Unknown(_) => {
            let time = session.operation_time();
            let committed = if let Some(receipt) = &receipt {
                let recorded = read_committed_document(store, &receipt.id, time)
                    .await?
                    .map(SharedArchiveReceipt::read)
                    .transpose()?;
                recorded.as_ref() == Some(receipt)
            } else {
                read_committed_stage(store, &staged.id, time)
                    .await?
                    .as_ref()
                    == Some(&final_stage)
            };
            if committed {
                Ok(winner)
            } else {
                Err(unavailable("checkpoint archive publication is uncertain"))
            }
        }
        _ => Err(unavailable("checkpoint archive publication is uncertain")),
    }
}

async fn read_committed_stage(
    store: &MongoCheckpointObjectStore,
    id: &str,
    operation_time: Option<Timestamp>,
) -> AdapterResult<Option<ManifestDoc>> {
    read_committed_document(store, id, operation_time)
        .await?
        .map(read_manifest)
        .transpose()
}

async fn read_committed_document(
    store: &MongoCheckpointObjectStore,
    id: &str,
    operation_time: Option<Timestamp>,
) -> AdapterResult<Option<mongodb::bson::Document>> {
    let time = operation_time
        .ok_or_else(|| unavailable("checkpoint archive commit has no reconciliation time"))?;
    let mut snapshot = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .map_err(|_| unavailable("checkpoint archive commit reconciliation failed"))?;
    store
        .manifests
        .find_one(doc! { "_id": id })
        .read_concern(ReadConcern::snapshot())
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut snapshot)
        .await
        .map_err(|_| unavailable("checkpoint archive commit reconciliation failed"))
}
