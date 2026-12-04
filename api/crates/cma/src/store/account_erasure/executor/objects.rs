//! EraseObjects and the object residue: the owner's document object prefix.
//!
//! Absence is a complete, successful listing of the owner prefix. A missing
//! object store adapter is not evidence: objects stored under an earlier
//! configuration may remain, so the step stays pending until the store is
//! configured and its listing is empty.
use super::*;

/// EraseObjects: delete the owner's document objects in bounded pages until a
/// fresh complete listing is empty.
pub(super) async fn erase_objects(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
) -> Result<StepOutcome, ErasureFailure> {
    let checkpoint = checkpoint::load(&executor.db, deletion).await?;
    let blobs = executor.blobs.as_ref().ok_or_else(unavailable)?;
    let Some(keys) = first_objects(blobs.as_ref(), subject).await? else {
        return Ok(done(
            deletion.inventory.clone(),
            BTreeMap::new(),
            &checkpoint,
        ));
    };
    if !blobs.deletion_supported() {
        return Err(refused(ErasureFailureCode::Unsupported));
    }
    for key in &keys {
        blobs.delete(key).await.map_err(|_| unavailable())?;
    }
    // The next run re-lists: only an empty fresh listing completes the step.
    Ok(pending(deletion.inventory.clone(), &checkpoint))
}

/// The owner's remaining objects, from a fresh complete listing.
pub(super) async fn remaining(
    executor: &ErasureExecutor,
    subject: &SubjectId,
) -> Result<u64, ErasureFailure> {
    let blobs = executor.blobs.as_ref().ok_or_else(unavailable)?;
    Ok(first_objects(blobs.as_ref(), subject)
        .await?
        .map_or(0, |keys| keys.len() as u64))
}

fn refused(reason: ErasureFailureCode) -> ErasureFailure {
    ErasureFailure::Blocked {
        reason: ErasureBlock::ObjectStoreRefused { reason },
    }
}

/// The first nonempty page of the owner's objects, or `None` once a complete
/// listing is empty. An empty page with a continuation is not the end.
pub(super) async fn first_objects(
    blobs: &dyn DocumentBlobMaintenance,
    subject: &SubjectId,
) -> Result<Option<Vec<String>>, ErasureFailure> {
    let prefix = object_prefix(subject);
    let mut cursor = None;
    loop {
        let page = blobs
            .list(&prefix, cursor.as_deref())
            .await
            .map_err(|_| unavailable())?;
        if !page.keys.is_empty() {
            return Ok(Some(page.keys));
        }
        match page.next {
            Some(next) => cursor = Some(next),
            None => return Ok(None),
        }
    }
}

/// The owner's object prefix, as document storage keys it.
pub(super) fn object_prefix(subject: &SubjectId) -> String {
    format!(
        "documents/{}/",
        layer2_core::document_artifacts::digest(subject.as_str().as_bytes())
    )
}
