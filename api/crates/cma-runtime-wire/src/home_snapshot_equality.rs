//! Exact comparisons for retained snapshot progress, independent of storage policy.
use crate::checkpoint::WriterState;
use crate::home_snapshot::HomeSnapshotObservation;
use crate::home_snapshot_export::HomeSnapshotExportReceipt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_snapshot_equality_spec.rs");

// Rule — Preserve every capture identity, capture-time spelling and readiness bit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_observation_equal(left, right)))]
pub fn same_snapshot_observation(left: &HomeSnapshotObservation, right: &HomeSnapshotObservation) -> bool {
    left.receipt.capture_id.as_str() == right.receipt.capture_id.as_str()
        && left.receipt.request_sha256.as_str() == right.receipt.request_sha256.as_str()
        && left.receipt.snapshot_reference.as_str() == right.receipt.snapshot_reference.as_str()
        && left.receipt.snapshot_generation.as_str() == right.receipt.snapshot_generation.as_str()
        && left.ready == right.ready
        && match (&left.captured_at, &right.captured_at) {
            (Some(a), Some(b)) => a.as_str() == b.as_str(),
            (None, None) => true,
            _ => false,
        }
}

// Rule — Preserve the whole export receipt, writer state, size and ordered conversation digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == snapshot_export_equal(left, right)))]
pub fn same_snapshot_export(left: &HomeSnapshotExportReceipt, right: &HomeSnapshotExportReceipt) -> bool {
    if left.request_sha256.as_str() != right.request_sha256.as_str()
        || left.checkpoint.epoch != right.checkpoint.epoch
        || left.checkpoint.object_reference.as_str() != right.checkpoint.object_reference.as_str()
        || left.checkpoint.sha256.as_str() != right.checkpoint.sha256.as_str()
        || !matches!(
            (left.checkpoint.writers, right.checkpoint.writers),
            (WriterState::Resumed, WriterState::Resumed) | (WriterState::Held, WriterState::Held)
        )
        || left.archive_bytes != right.archive_bytes
        || left.conversations.len() != right.conversations.len()
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left.conversations.len() == right.conversations.len(),
            forall |i: int| 0 <= i < index ==>
                retained_conversation_equal(#[trigger] left.conversations@[i], right.conversations@[i]),
    ))]
    for index in 0..left.conversations.len() {
        let a = &left.conversations[index];
        let b = &right.conversations[index];
        if a.identity.agent_id.as_str() != b.identity.agent_id.as_str()
            || a.identity.conversation_id.as_str() != b.identity.conversation_id.as_str()
            || a.archive_sha256.as_str() != b.archive_sha256.as_str()
        {
            return false;
        }
    }
    true
}
