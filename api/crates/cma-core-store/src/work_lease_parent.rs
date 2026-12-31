//! Fence the original parent in the transaction renewing Workspace custody.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{sandbox_storage::signed, DOCUMENT_SCHEMA_VERSION};

pub async fn fence_parent_transaction<E>(
    rows: &Collection<Document>,
    claimed: &Workspace,
    session: &mut ClientSession,
    create_owns_workspace: fn(&Document, &Workspace) -> bool,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    constrain_filter: fn(Document, &str) -> Result<Document, SandboxStoreError>,
) -> Result<bool, E>
where
    E: From<mongodb::error::Error> + From<SandboxStoreError>,
{
    let parent = rows
        .find_one(doc! {"_id":claimed.sandbox_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    if create_owns_workspace(&parent, claimed) {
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
    let locked = rows
        .update_one(
            constrain_filter(
                doc! {
                    "_id":parent.id.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
                    "revision":signed(parent.revision,"renewal parent revision")
                        .map_err(|_| SandboxStoreError::Conflict)?,
                    "$or":[{"runtime_writer_claim_fence":{"$exists":false}},
                        {"runtime_writer_claim_fence":{"$type":"long","$lt":i64::MAX}}],
                },
                parent.id.as_str(),
            )?,
            doc! {"$inc":{"runtime_writer_claim_fence":1_i64}},
        )
        .session(&mut *session)
        .await?;
    if locked.matched_count != 1 {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(true)
}
