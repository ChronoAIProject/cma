//! Fence the original parent in the transaction renewing Workspace custody.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::{sandbox_storage::signed, worktrees::rules::cas_matched_one, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::parent_renewal_allowed;

// formal: core — Fence the exact ordinary renewal parent in the caller transaction. | BSON decoder and MongoDB session | Preserve the original cold-create refusal before decode, parent state, signed filter, publication guards and update acknowledgment. Also decided by cma_kit_mongo::integer::signed_value, worktrees::rules::cas_matched_one. | work_lease_parent::rules::parent_renewal_allowed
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
    if !parent_renewal_allowed(
        parent.owner.as_str(),
        claimed.owner.as_str(),
        parent.retirement_archive_pending(),
        parent.lifecycle.checkpoint_capture.is_some(),
        parent.status == SandboxStatus::Rotating,
        parent.defers_lifecycle_workspace(claimed),
    ) {
        return Ok(false);
    }
    let id = parent.id.as_str();
    let (filter, update) = parent_fence_documents(id, parent.revision)?;
    let locked = rows
        .update_one(constrain_filter(filter, id)?, update)
        .session(&mut *session)
        .await?;
    if !cas_matched_one(locked.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(true)
}

// formal: no decision — Render the versioned parent selector and its one-step increment. cma_kit_mongo::integer::signed_value refuses a revision that BSON cannot store.
pub fn parent_fence_documents(
    id: &str,
    revision: u64,
) -> Result<(Document, Document), SandboxStoreError> {
    let revision =
        signed(revision, "renewal parent revision").map_err(|_| SandboxStoreError::Conflict)?;
    Ok((
        doc! {
            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": revision,
            "$or": [
                {"runtime_writer_claim_fence": {"$exists": false}},
                {"runtime_writer_claim_fence": {"$type": "long", "$lt": i64::MAX}},
            ],
        },
        doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
    ))
}
