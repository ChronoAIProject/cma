//! Validation of retained checkpoint history, rotation accounting and archive evidence.

use std::cmp::Ordering;

use crate::status::SandboxStatus;
use cma_types::resource_access::digest_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_checkpoint_validation_spec.rs");

/// A previous checkpoint requires a latest checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == checkpoint_history_presence_rule(latest, previous)
))]
pub fn checkpoint_history_presence(latest: bool, previous: bool) -> bool {
    !previous || latest
}

/// After validating both checkpoints, require the latest epoch to be strictly greater.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == checkpoint_history_epoch_rule(latest, previous)
))]
pub fn checkpoint_history_epoch(latest: Option<u64>, previous: u64) -> bool {
    matches!(latest, Some(epoch) if epoch > previous)
}

/// Rotation zero has no timestamp. A positive count requires a parsed timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == rotation_accounting_rule(rotations, timestamp)
))]
pub fn rotation_accounting_valid(rotations: u32, timestamp: Option<Option<u64>>) -> bool {
    match timestamp {
        None => rotations == 0,
        Some(parsed) => rotations != 0 && parsed.is_some(),
    }
}

/// Each field is the digest of its own retained archive record.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == retirement_archive_digests_rule(first, second, third)
))]
pub fn retirement_archive_digests(first: &str, second: &str, third: &str) -> bool {
    digest_valid(first) && digest_valid(second) && digest_valid(third)
}

/// Check the package version and the original non-nil UUID in canonical spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == retirement_archive_header_rule(format, nil, operation, canonical)
))]
pub fn retirement_archive_header(format: u32, nil: bool, operation: &str, canonical: &str) -> bool {
    format == 1 && !nil && operation == canonical
}

/// A retained archive requirement is legal while retiring. Retirement requires its receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == retirement_archive_phase_rule(status, verified)
))]
pub fn retirement_archive_phase(status: SandboxStatus, verified: bool) -> bool {
    matches!(status, SandboxStatus::Retiring)
        || (matches!(status, SandboxStatus::Retired) && verified)
}

/// Check recorded checkpoint fields before reading any conversation entry.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == checkpoint_record_rule(epoch, object, archive, manifest, sealed_at)
))]
pub fn checkpoint_record_valid(
    epoch: u64,
    object: &str,
    archive: &str,
    manifest: &str,
    sealed_at: Option<u64>,
) -> bool {
    epoch != 0
        && cma_types::nonblank(object)
        && digest_valid(archive)
        && digest_valid(manifest)
        && sealed_at.is_some()
}

/// Check the actual conversation evidence, UTF-8 length and the preceding Agent order.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == checkpoint_conversation_rule(agent, conversation, archive, previous_order, new_conversation)
))]
pub fn checkpoint_conversation_valid(
    agent: &str,
    conversation: &str,
    archive: &str,
    previous_order: Option<Ordering>,
    new_conversation: bool,
) -> bool {
    cma_types::nonblank(agent)
        && cma_types::nonblank(conversation)
        && conversation.as_bytes().len() <= 512
        && digest_valid(archive)
        && !matches!(previous_order, Some(Ordering::Equal | Ordering::Greater))
        && new_conversation
}

/// Compare the digest of the original manifest framing with the retained digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == checkpoint_manifest_rule(computed, retained)
))]
pub fn checkpoint_manifest_matches(computed: &str, retained: &str) -> bool {
    computed == retained
}

/// Encode a framing length only when it fits in the manifest's unsigned word.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded =>
    ensures checkpoint_framed_length_rule(length, encoded)
))]
pub fn checkpoint_framed_length(length: u128) -> Option<u64> {
    if length <= u64::MAX as u128 {
        Some(length as u64)
    } else {
        None
    }
}
