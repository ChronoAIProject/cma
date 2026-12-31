//! The captured source that a consented reopen of a retained Agent is bound to.
use layer2_core::sandbox::store::SandboxStoreError;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::agent_log_segments::{
    capture::{points_transaction, CaptureScope, CaptureStore, CapturedLog},
    reads::creation_location,
    TransactionLogError,
};
use crate::agent_log_storage::legacy_append::ensure_reopen_capacity_for;

pub mod rules;
use rules::{reopen_lineage, ReopenLineage};

// formal: core — Bind a consented reopen to its exact captured source. | MongoDB driver, serde_json and SHA-256 | Room for the reopened rows is checked first. The digest covers the Head, the active leaves and the projection. | sandbox_storage::reopen_source::rules::reopen_lineage
pub async fn reopen_source_digest<S: CaptureStore>(
    store: &S,
    source: &CapturedLog<S::Identity>,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Result<Vec<u8>, TransactionLogError> {
    let head = source.active_head();
    // Reserve the same normal-capacity startup allowance as legacy reopening.
    // Reopening itself does not admit rollover or consume stop/delete reserves.
    ensure_reopen_capacity_for(head.active_count as u64, head.active_bytes as usize)?;
    let first = points_transaction(store, source, &[1], scope).await?.pop();
    let created = first.as_ref().map(|row| creation_location(&row.kind));
    let agent = source.agent();
    let lineage = reopen_lineage(
        created,
        agent.workspace_id.as_str(),
        agent.creation_worktree_id().as_str(),
    );
    match lineage {
        ReopenLineage::Exact => {}
        ReopenLineage::Missing => return Err(SandboxStoreError::SequenceConflict.into()),
        ReopenLineage::Differs => {
            return Err(
                SandboxStoreError::Corrupt("retained creation lineage differs".into()).into(),
            )
        }
    }
    // The immutable previous seal binds the full closed prefix; exact active
    // leaves cover the suffix. No original text is copied into consent metadata.
    let covered = (head, source.active_leaf_digests(), source.projection());
    Ok(source_digest(&covered)?)
}

// formal: blocked — Hash the encoded source under its own domain. | serde_json and SHA-256 | No choice here. A source that cannot be encoded is corrupt. | reopen_source::a_source_digest_covers_its_domain_and_its_encoding
#[doc(hidden)]
pub fn source_digest(source: &impl Serialize) -> Result<Vec<u8>, SandboxStoreError> {
    let encoded = serde_json::to_vec(source)
        .map_err(|_| SandboxStoreError::Corrupt("retained source cannot be encoded".into()))?;
    let mut digest = Sha256::new();
    digest.update(b"cma.retained-reopen.segmented-source.v1\0");
    digest.update(encoded);
    Ok(digest.finalize().to_vec())
}
