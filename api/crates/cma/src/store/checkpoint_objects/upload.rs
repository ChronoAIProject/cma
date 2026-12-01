use std::time::{Duration, SystemTime};

use layer3_adapter::hosted::{CheckpointArchiveReceipt, CheckpointArchiveUpload};
use mongodb::bson::{doc, DateTime};
use sha2::{Digest, Sha256};

use super::model::{find_manifest, read_manifest, ArchiveIdentity, ArchiveState, ManifestDoc};
use super::{publication, rejected, unavailable, AdapterResult, MongoCheckpointObjectStore};
use crate::store::CheckpointBlobStore;

const MAX_STAGE_ATTEMPTS: usize = 5;

pub(super) async fn upload(
    store: &MongoCheckpointObjectStore,
    sandbox_id: &str,
    origin: super::model::SnapshotExportOrigin,
    archive: CheckpointArchiveUpload,
) -> AdapterResult<CheckpointArchiveReceipt> {
    let identity = ArchiveIdentity::from_input(
        archive.object_reference.clone(),
        archive.sha256.clone(),
        archive.size_bytes,
    )?;
    let candidate =
        ManifestDoc::for_snapshot_export(sandbox_id, &identity, origin, DateTime::now())?;
    let (stage, resumed) =
        if let Some(recorded) = existing_stage(store, &candidate, &identity).await? {
            (recorded, true)
        } else {
            admit_or_resume(store, candidate, &identity).await?
        };
    if stage.state == ArchiveState::Published {
        verify_replay(store, &stage, &identity, archive).await?;
        return Ok(identity.receipt());
    }
    if let Some(winner) = find_manifest(store, sandbox_id, &identity.object_reference).await? {
        verify_replay(store, &winner, &identity, archive).await?;
        let registered = publish_or_reconcile(store, &stage, &identity, Some(&winner)).await?;
        if registered.id != winner.id {
            return Err(unavailable("checkpoint archive reuse target changed"));
        }
        publication::verify_published(store, &registered).await?;
        return Ok(identity.receipt());
    }
    if resumed {
        let remaining = remaining_upload_time(&stage, SystemTime::now())?;
        tokio::time::timeout(remaining, async {
            match verified_object(store.objects.as_ref(), &stage, &identity).await {
                Ok(()) => verify_input(archive, &identity).await,
                Err(layer3_adapter::AdapterError::Unavailable(_)) => {
                    store.objects.upload(&stage.object_key, archive).await
                }
                Err(error) => Err(error),
            }
        })
        .await
        .map_err(|_| unavailable("checkpoint archive upload lifetime expired"))??;
    } else {
        transfer_before_deadline(store.objects.as_ref(), &stage, archive, SystemTime::now())
            .await?;
    }
    let winner = publish_or_reconcile(store, &stage, &identity, None).await?;
    if winner.id != stage.id {
        verified_object(store.objects.as_ref(), &winner, &identity).await?;
        publication::verify_published(store, &winner).await?;
    }
    Ok(identity.receipt())
}

async fn admit_or_resume(
    store: &MongoCheckpointObjectStore,
    candidate: ManifestDoc,
    identity: &ArchiveIdentity,
) -> AdapterResult<(ManifestDoc, bool)> {
    for attempt in 1..=MAX_STAGE_ATTEMPTS {
        match publication::admit(store, &candidate).await {
            Ok(()) => return Ok((candidate, false)),
            Err(error @ layer3_adapter::AdapterError::Rejected(_)) => return Err(error),
            Err(error) => {
                if let Some(recorded) = existing_stage(store, &candidate, identity).await? {
                    return Ok((recorded, true));
                }
                if attempt == MAX_STAGE_ATTEMPTS {
                    return Err(error);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    unreachable!("archive admission attempts are nonzero")
}

async fn existing_stage(
    store: &MongoCheckpointObjectStore,
    candidate: &ManifestDoc,
    identity: &ArchiveIdentity,
) -> AdapterResult<Option<ManifestDoc>> {
    let Some(row) = store
        .manifests
        .find_one(doc! { "_id": &candidate.id })
        .await
        .map_err(|_| unavailable("checkpoint archive stage lookup failed"))?
    else {
        let deleted = store
            .tombstones
            .find_one(doc! { "_id": &candidate.id })
            .await
            .map_err(|_| unavailable("checkpoint archive deletion fence is unavailable"))?;
        let accepted = publication::shared_receipt(store, candidate, identity).await?;
        return if accepted.is_none() && deleted.is_some() {
            Err(rejected("snapshot export stage was deleted"))
        } else {
            Ok(accepted)
        };
    };
    publication::verify_active(store, &candidate.sandbox_id).await?;
    let recorded = read_manifest(row)?;
    if recorded.snapshot_export != candidate.snapshot_export
        || !recorded.matches(&candidate.sandbox_id, identity)
        || recorded.object_key != candidate.object_key
    {
        return Err(rejected("snapshot export stage has conflicting metadata"));
    }
    match recorded.state {
        ArchiveState::Published => Ok(Some(recorded)),
        ArchiveState::Uploading => {
            remaining_upload_time(&recorded, SystemTime::now())?;
            Ok(Some(recorded))
        }
        ArchiveState::Deleting => publication::shared_receipt(store, candidate, identity)
            .await?
            .map(Some)
            .ok_or_else(|| rejected("snapshot export stage is being deleted")),
    }
}

async fn publish_or_reconcile(
    store: &MongoCheckpointObjectStore,
    stage: &ManifestDoc,
    identity: &ArchiveIdentity,
    reuse_winner: Option<&ManifestDoc>,
) -> AdapterResult<ManifestDoc> {
    for attempt in 1..=MAX_STAGE_ATTEMPTS {
        let result = match reuse_winner {
            Some(winner) => publication::reuse(store, stage, identity, winner).await,
            None => publication::publish(store, stage, identity).await,
        };
        match result {
            Ok(winner) => return Ok(winner),
            Err(error) => {
                // A concurrent retry may commit this exact stage before its peer.
                let Some(recorded) = existing_stage(store, stage, identity).await? else {
                    return Err(error);
                };
                if recorded.state == ArchiveState::Published {
                    return Ok(recorded);
                }
                if attempt == MAX_STAGE_ATTEMPTS
                    || matches!(error, layer3_adapter::AdapterError::Rejected(_))
                {
                    return Err(error);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    unreachable!("archive publication attempts are nonzero")
}

async fn verify_replay(
    store: &MongoCheckpointObjectStore,
    stage: &ManifestDoc,
    identity: &ArchiveIdentity,
    archive: CheckpointArchiveUpload,
) -> AdapterResult<()> {
    publication::verify_active(store, &stage.sandbox_id).await?;
    if !stage.matches(&stage.sandbox_id, identity) {
        return Err(rejected(
            "checkpoint archive reference has conflicting metadata",
        ));
    }
    verify_input(archive, identity).await?;
    verified_object(store.objects.as_ref(), stage, identity).await?;
    publication::verify_published(store, stage).await
}

async fn verify_input(
    mut archive: CheckpointArchiveUpload,
    identity: &ArchiveIdentity,
) -> AdapterResult<()> {
    let mut size = 0_u64;
    let mut digest = Sha256::new();
    while let Some(chunk) = archive.chunks.recv().await {
        let chunk = chunk?;
        size = size
            .checked_add(chunk.len() as u64)
            .filter(|size| *size <= identity.size_bytes)
            .ok_or_else(|| rejected("checkpoint archive replay exceeds its declared size"))?;
        digest.update(chunk);
    }
    if size != identity.size_bytes || format!("{:x}", digest.finalize()) != identity.sha256 {
        return Err(rejected(
            "checkpoint archive replay failed integrity verification",
        ));
    }
    Ok(())
}

async fn verified_object(
    objects: &dyn CheckpointBlobStore,
    stage: &ManifestDoc,
    identity: &ArchiveIdentity,
) -> AdapterResult<()> {
    let mut retained = objects
        .download(
            &stage.object_key,
            &identity.object_reference,
            &identity.sha256,
            identity.size_bytes,
        )
        .await?
        .chunks;
    while let Some(chunk) = retained.recv().await {
        chunk?;
    }
    Ok(())
}

fn remaining_upload_time(stage: &ManifestDoc, now: SystemTime) -> AdapterResult<Duration> {
    stage
        .cleanup_after
        .to_system_time()
        .duration_since(now)
        .ok()
        .filter(|remaining| !remaining.is_zero())
        .ok_or_else(|| unavailable("checkpoint archive upload lifetime expired"))
}

async fn transfer_before_deadline(
    objects: &dyn CheckpointBlobStore,
    staged: &ManifestDoc,
    archive: CheckpointArchiveUpload,
    now: SystemTime,
) -> AdapterResult<()> {
    let remaining = remaining_upload_time(staged, now)?;
    tokio::time::timeout(remaining, objects.upload(&staged.object_key, archive))
        .await
        .map_err(|_| unavailable("checkpoint archive upload lifetime expired"))?
}

#[cfg(test)]
#[path = "upload_tests.rs"]
mod tests;
