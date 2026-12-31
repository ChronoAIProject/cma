//! Write the aggregates of one worker publication at the revisions that its transaction read.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{store::SandboxStoreError, Worktree};
use mongodb::{
    bson::{doc, Bson},
    ClientSession,
};

use crate::{
    agent_admission_errors::ApplyError,
    lifecycle_transaction::integrity_write::classify_aggregate_write,
    worktrees::{rules::cas_matched_one, worktree_replacement_fields},
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

/// Write the next Worktree over exactly the one that the transaction read.
// formal: core — Replace one unchanged Worktree, and report every other result as a conflict. | MongoDB driver and BSON | The filter names the revision, the owner, the parents and the checkout that were read. Also decided by lifecycle_transaction::publication_rules::publication_write_failure. | worktrees::rules::cas_matched_one
pub async fn advance_worktree(
    store: &CoreStore,
    current: &Worktree,
    next: &Worktree,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let agent = current.agent_id.as_ref();
    let agent = agent.map_or(Bson::Null, |id| Bson::from(id.as_str()));
    let status = record_bson(&current.status).map_err(corrupt)?;
    let revision = signed(current.revision, "worktree revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "workspace_id": current.workspace_id.as_str(),
        "sandbox_id": current.sandbox_id.as_str(),
        "owner": current.owner.as_str(),
        "name": &current.name,
        "status": status,
        "revision": revision,
        "record.path": &current.path,
        "record.branch": &current.branch,
        "record.base_commit": &current.base_commit,
        "record.agent_id": agent,
    };
    let fields = worktree_replacement_fields(next).map_err(ApplyError::Domain)?;
    let advanced = store
        .worktree_rows()
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await
        .map_err(classify_aggregate_write)?;
    if cas_matched_one(advanced.matched_count) {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: no decision — Report a value that cannot be stored with the text of its encoder.
fn corrupt(error: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error))
}
