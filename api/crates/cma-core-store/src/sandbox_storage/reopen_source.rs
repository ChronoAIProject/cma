//! The captured source that a consented reopen of a retained Agent is bound to.
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::AgentLogKind;
use sha2::{Digest, Sha256};

use crate::agent_log_segments::{
    capture::{points_transaction, CaptureScope, CaptureStore, CapturedLog},
    TransactionLogError,
};
use crate::agent_log_storage::legacy_append::ensure_reopen_capacity_for;

pub async fn reopen_source_digest<S: CaptureStore>(
    store: &S,
    source: &CapturedLog<S::Identity>,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Result<Vec<u8>, TransactionLogError> {
    let head = source.active_head();
    // Reserve the same normal-capacity startup allowance as legacy reopening.
    // Reopening itself does not admit rollover or consume stop/delete reserves.
    ensure_reopen_capacity_for(head.active_count as u64, head.active_bytes as usize)?;
    let creation = points_transaction(store, source, &[1], scope)
        .await?
        .pop()
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let agent = source.agent();
    if !matches!(creation.kind, AgentLogKind::Created { workspace_id, worktree_id }
        if workspace_id == agent.workspace_id && &worktree_id == agent.creation_worktree_id())
    {
        return Err(SandboxStoreError::Corrupt("retained creation lineage differs".into()).into());
    }
    // The immutable previous seal binds the full closed prefix; exact active
    // leaves cover the suffix. No original text is copied into consent metadata.
    let encoded = serde_json::to_vec(&(head, source.active_leaf_digests(), source.projection()))
        .map_err(|_| SandboxStoreError::Corrupt("retained source cannot be encoded".into()))?;
    let mut digest = Sha256::new();
    digest.update(b"cma.retained-reopen.segmented-source.v1\0");
    digest.update(encoded);
    Ok(digest.finalize().to_vec())
}
