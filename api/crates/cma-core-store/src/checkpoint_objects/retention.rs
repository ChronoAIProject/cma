//! Retire published checkpoint archives that left the retained generations.

use layer2_core::sandbox::SandboxCheckpointRef;
use mongodb::bson::{doc, DateTime, Document};
use mongodb::{ClientSession, Collection};

use super::model::read_manifest;
use super::retention_rules::{
    checkpoint_archive_eviction, checkpoint_archive_retired, CheckpointArchiveEviction,
    CheckpointArchiveEvidence, CheckpointArchiveRetirement,
};

pub enum RetentionError {
    Corrupt(&'static str),
    Driver(mongodb::error::Error),
}

// formal: core — Retire the exact published manifest of the evicted checkpoint, and refuse a stored identity that differs. | checkpoint_objects::retention_rules::checkpoint_archive_eviction
pub async fn prune_evicted(
    manifests: &Collection<Document>,
    sandbox_id: &str,
    checkpoint: &SandboxCheckpointRef,
    session: &mut ClientSession,
) -> Result<(), RetentionError> {
    let manifest = manifests
        .find_one(doc! { "sandbox_id": sandbox_id, "object_reference": &checkpoint.object_reference, "state": "published" })
        .session(&mut *session)
        .await
        .map_err(RetentionError::Driver)?
        .map(read_manifest)
        .transpose()
        .map_err(|_| RetentionError::Corrupt("evicted checkpoint metadata is corrupt"))?;
    let evidence = manifest.as_ref().map(|manifest| CheckpointArchiveEvidence {
        id: &manifest.id,
        sandbox_id: &manifest.sandbox_id,
        object_reference: &manifest.object_reference,
        sha256: &manifest.sha256,
    });
    match checkpoint_archive_eviction(
        evidence,
        sandbox_id,
        &checkpoint.object_reference,
        &checkpoint.sha256,
    ) {
        CheckpointArchiveEviction::Absent => Ok(()),
        CheckpointArchiveEviction::Foreign => Err(RetentionError::Corrupt(
            "evicted checkpoint identity is corrupt",
        )),
        CheckpointArchiveEviction::Retire(change) => retire(manifests, change, session).await,
    }
}

// formal: core — Require one published manifest to change on the caller's session. | checkpoint_objects::retention_rules::checkpoint_archive_retired
async fn retire(
    manifests: &Collection<Document>,
    change: CheckpointArchiveRetirement<'_>,
    session: &mut ClientSession,
) -> Result<(), RetentionError> {
    // Publication authority and durable external-deletion intent move together.
    let result = manifests
        .update_one(
            doc! { "_id": change.id, "state": change.from },
            doc! { "$set": { "state": change.to, "cleanup_after": DateTime::now() } },
        )
        .session(session)
        .await
        .map_err(RetentionError::Driver)?;
    if checkpoint_archive_retired(result.matched_count) {
        Ok(())
    } else {
        Err(RetentionError::Corrupt(
            "evicted checkpoint changed during retention",
        ))
    }
}
