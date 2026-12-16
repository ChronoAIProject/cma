//! Fence the original parent in the transaction renewing Workspace custody.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxStatus, Workspace};
use mongodb::bson::doc;

use super::sandbox_mongo::{signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::sandboxes::read_sandbox;
use super::work_publication::FenceError;

pub(super) async fn fence_parent_transaction(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    session: &mut mongodb::ClientSession,
) -> Result<bool, FenceError> {
    let parent = store
        .sandboxes
        .find_one(doc! {"_id":claimed.sandbox_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    if MongoSandboxStore::create_owns_workspace(&parent, claimed) {
        return Ok(false);
    }
    let parent = read_sandbox(&parent)?;
    if parent.owner != claimed.owner
        || parent.retirement_archive_pending()
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.status == SandboxStatus::Rotating
        || parent.defers_lifecycle_workspace(claimed)
    {
        return Ok(false);
    }
    let locked = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(crate::store::work_publication::parent(
                crate::store::work_publication::sandbox(
                    doc! {
                        "_id":parent.id.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
                        "revision":signed(parent.revision,"renewal parent revision")
                            .map_err(|_| SandboxStoreError::Conflict)?,
                        "$or":[{"runtime_writer_claim_fence":{"$exists":false}},
                            {"runtime_writer_claim_fence":{"$type":"long","$lt":i64::MAX}}],
                    },
                    parent.id.as_str(),
                )?,
                parent.id.as_str(),
            )?),
            doc! {"$inc":{"runtime_writer_claim_fence":1_i64}},
        )
        .session(&mut *session)
        .await?;
    if locked.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(true)
}
