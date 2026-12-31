//! Revive the paused parent of a new Workspace in the admission transaction.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEvent, SandboxEventKind, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};

use crate::sandbox_storage::unsigned;
use crate::workspace_admission_retry::ApplyError;
use crate::worktrees::rules::cas_matched_one;

pub mod rules;
use rules::{revival_epoch, revival_sequence};

/// The operation that revives the parent, one for each Workspace and parent revision.
pub struct WorkspaceRevival {
    pub operation_id: String,
    pub owner_epoch: u64,
}

// formal: core — Name the revive operation of one Workspace and parent revision. | layer2-core key tree and BSON epoch reader | The caller reads the epoch and refuses one that is not positive. | workspace_revival::rules::revival_epoch
pub fn prepare_workspace_revival(
    sandbox: &Sandbox,
    row: &Document,
    workspace_id: &str,
    read_epoch: fn(&Document) -> Result<Option<i64>, SandboxStoreError>,
) -> Result<WorkspaceRevival, SandboxStoreError> {
    let owner_epoch = revival_epoch(read_epoch(row)?);
    let operation_id =
        DeterministicKeyTree::new(sandbox.id.as_str(), workspace_id, sandbox.revision)
            .supervisor_operation_key("workspace-admission.revive")
            .to_string();
    Ok(WorkspaceRevival {
        operation_id,
        owner_epoch,
    })
}

// formal: core — Keep the creation activity and the status event in the admission transaction. | MongoDB session | Update only a reviving parent whose status event has the expected sequence. Also decided by worktrees::rules::cas_matched_one. | workspace_revival::rules::revival_sequence
pub async fn record_workspace_revival(
    sandboxes: &Collection<Document>,
    session: &mut ClientSession,
    sandbox: &Sandbox,
    row: &Document,
    revived: SandboxStatus,
    event_at: &str,
) -> Result<SandboxEvent, ApplyError> {
    // Revive already appended the status event. Keep creation activity and
    // the event receipt in the same transaction as the Workspace insert.
    let conflict = || ApplyError::Domain(SandboxStoreError::SequenceConflict);
    let seq = revival_sequence(row.get_i64("last_seq").ok()).ok_or_else(conflict)?;
    let updated = sandboxes
        .update_one(
            doc! { "_id": sandbox.id.as_str(), "status": "reviving", "last_seq": seq },
            doc! { "$set": { "record.last_activity_at": event_at } },
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if !cas_matched_one(updated.matched_count) {
        return Err(conflict());
    }
    Ok(SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: unsigned(seq, "sandbox event sequence")
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
        appended_at: event_at.to_owned(),
        kind: SandboxEventKind::StatusChanged {
            from: sandbox.status,
            to: revived,
        },
    })
}
