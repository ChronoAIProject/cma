//! Complete the sibling writes in the caller's Delete publication transaction.

use super::*;
use crate::store::{workspace_removal::TombstoneParent, worktrees::worktree_replacement_fields};
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
use layer2_core::sandbox::SandboxEventKind;

pub(in crate::store) async fn settle_delete_companions(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
    tombstones: Option<(u64, Vec<IncarnationPath>)>,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let current = &snapshot.agent;
    fence_control_lineage(store, snapshot, &lease.op_id, tx)
        .await
        .map_err(lineage_error)?;
    if let Some((sandbox_fence, paths)) = tombstones {
        store
            .append_dir_tombstones(
                tx,
                &TombstoneParent {
                    sandbox: &snapshot.sandbox,
                    op_fence: sandbox_fence,
                },
                &paths,
            )
            .await
            .map_err(|error| match error {
                crate::store::workspace_admission::ApplyError::Domain(error) => error,
                crate::store::workspace_admission::ApplyError::Retry(error)
                | crate::store::workspace_admission::ApplyError::Driver(error) => {
                    unavailable_store(error)
                }
            })?;
    }
    settle_removed_worktree(store, tx, snapshot, lease).await?;
    for event in [
        (snapshot.worktree.status != WorktreeStatus::Removed).then(|| {
            SandboxEventKind::WorktreeRemoved {
                workspace_id: current.workspace_id.clone(),
                worktree_id: current.worktree_id.clone(),
            }
        }),
        Some(SandboxEventKind::AgentDeleted {
            agent_id: current.id.clone(),
        }),
    ]
    .into_iter()
    .flatten()
    {
        crate::store::sandbox_events::append_in_transaction(
            store,
            tx,
            &current.sandbox_id,
            at.into(),
            event,
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
            crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                unavailable_store(error)
            }
        })?;
    }
    Ok(())
}

async fn settle_removed_worktree(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    let mut removed = snapshot.worktree.clone();
    if removed.status == WorktreeStatus::Removed {
        return Ok(());
    }
    removed.status = WorktreeStatus::Removed;
    removed.revision = removed
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease = mongodb::bson::serialize_to_document(lease).map_err(unavailable_store)?;
    match preempt_with_fence(
        &store.worktrees,
        tx,
        removed.id.as_str(),
        lease,
        doc! {"$set": worktree_replacement_fields(&removed)?},
    )
    .await
    .map_err(guard_error)?
    {
        PreemptionOutcome::Applied { .. } => Ok(()),
        _ => Err(SandboxStoreError::Conflict),
    }
}
