//! Fence the original parent in the transaction renewing Workspace custody.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus, Workspace};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use crate::{sandbox_storage::signed, worktrees::rules::cas_matched_one, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{next_fence_step, parent_renewal_allowed, FenceTerm};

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

// formal: core — Accept a fence that is missing or can still advance, in this order. | BSON Document | Write the proved terms for the named field. | work_lease_parent::rules::next_fence_step
pub fn advancing_fence(field: &str) -> Vec<Bson> {
    let term = |term| match term {
        FenceTerm::Missing => Bson::Document(doc! {(field): {"$exists": false}}),
        FenceTerm::LongBelow(limit) => {
            Bson::Document(doc! {(field): {"$type": "long", "$lt": limit}})
        }
    };
    Vec::from(next_fence_step().accepted.map(term))
}

// formal: core — Advance the named fence by the proved step. | BSON Document | Write one `$inc`. | work_lease_parent::rules::next_fence_step
pub fn fence_increment(field: &str) -> Document {
    doc! {"$inc": {(field): next_fence_step().step}}
}

// formal: core — Select the parent at its version and revision while its writer fence can advance. | BSON Document | Refuse a revision that BSON cannot store. Also decided by cma_kit_mongo::integer::signed_value. | work_lease_parent::rules::next_fence_step
pub fn parent_fence_documents(
    id: &str,
    revision: u64,
) -> Result<(Document, Document), SandboxStoreError> {
    let revision =
        signed(revision, "renewal parent revision").map_err(|_| SandboxStoreError::Conflict)?;
    Ok((
        doc! {
            "_id": id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": revision,
            "$or": advancing_fence("runtime_writer_claim_fence"),
        },
        fence_increment("runtime_writer_claim_fence"),
    ))
}
