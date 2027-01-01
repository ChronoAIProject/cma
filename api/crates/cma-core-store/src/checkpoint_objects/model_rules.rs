//! The historic grammar for retained checkpoint archive coordinates.

use crate::{checkpoint_tombstone::checkpoint_tombstone_id_valid, rules::lower_hex_64};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CHECKPOINT_ARCHIVE_UPLOADING: u8 = 0;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CHECKPOINT_ARCHIVE_PUBLISHED: u8 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CHECKPOINT_ARCHIVE_DELETING: u8 = 2;

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_sandbox_id_rule(id@, valid)
))]
pub fn checkpoint_archive_sandbox_id_valid(id: &[u8]) -> bool {
    if id.len() <= 4
        || id.len() > 128
        || id[0] != b's'
        || id[1] != b'b'
        || id[2] != b'x'
        || id[3] != b'_'
    {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            4 <= index <= id.len(), 4 < id.len() <= 128,
            id@[0] == b's', id@[1] == b'b', id@[2] == b'x', id@[3] == b'_',
            forall |i: int| 4 <= i < index ==> checkpoint_archive_sandbox_byte(#[trigger] id@[i]),
        decreases id.len() - index,
    ))]
    while index < id.len() {
        if !matches!(id[index], b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_capture_rule(epoch, fence, valid)
))]
pub fn checkpoint_archive_capture_valid(epoch: u64, fence: u64) -> bool {
    epoch != 0 && fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(digest =>
    ensures checkpoint_archive_reference_rule(reference@, digest)
))]
pub fn checkpoint_archive_reference_digest(reference: &[u8]) -> Option<&[u8]> {
    if reference.len() != 73
        || reference[0] != b'h'
        || reference[1] != b'o'
        || reference[2] != b'm'
        || reference[3] != b'e'
        || reference[4] != b'-'
        || reference[69] != b'.'
        || reference[70] != b'c'
        || reference[71] != b'm'
        || reference[72] != b'a'
    {
        return None;
    }
    let digest = &reference[5..69];
    if !lower_hex_64(digest) {
        return None;
    }
    Some(digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_digest_size_rule(reference@, expected@, size, limit, valid)
))]
pub fn checkpoint_archive_digest_and_size_valid(
    reference: &[u8],
    expected: &[u8],
    size: u64,
    limit: u64,
) -> bool {
    let Some(digest) = checkpoint_archive_reference_digest(reference) else {
        return false;
    };
    if expected.len() != digest.len() || size == 0 || size > limit {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= digest.len(), expected.len() == digest.len(),
            1 <= size <= limit, checkpoint_archive_reference_rule(reference@, Some(digest)),
            forall |i: int| 0 <= i < index ==> #[trigger] digest@[i] == expected@[i],
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        if digest[index] != expected[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_manifest_identity_rule(version, sandbox@, id@, valid)
))]
pub fn checkpoint_archive_manifest_identity_valid(version: i64, sandbox: &[u8], id: &[u8]) -> bool {
    version == crate::DOCUMENT_SCHEMA_VERSION
        && checkpoint_archive_sandbox_id_valid(sandbox)
        && checkpoint_tombstone_id_valid(id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_storage_key_rule(stored_key, stored_id, legacy_key, versioned_key, derived_id, valid)
))]
pub fn checkpoint_archive_storage_key_matches(
    stored_key: &str,
    stored_id: &str,
    legacy_key: &str,
    versioned_key: &str,
    derived_id: Option<Option<&str>>,
) -> bool {
    match derived_id {
        Some(Some(id)) => id == stored_id && stored_key == versioned_key,
        Some(None) => false,
        None => stored_key == legacy_key || stored_key == versioned_key,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_lifecycle_rule(state, confirmed, cleanup_ms, valid)
))]
pub fn checkpoint_archive_lifecycle_valid(state: u8, confirmed: bool, cleanup_ms: i64) -> bool {
    cleanup_ms > 0
        && match state {
            CHECKPOINT_ARCHIVE_UPLOADING => !confirmed,
            CHECKPOINT_ARCHIVE_PUBLISHED => confirmed,
            CHECKPOINT_ARCHIVE_DELETING => true,
            _ => false,
        }
}

// Rule — An identified manifest must retain its stage, lifecycle and exact bounded payload.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures checkpoint_archive_manifest_admission_rule(
        stage_valid, state, confirmed, cleanup_ms, reference@, digest@, size, limit, valid,
    )
))]
pub fn checkpoint_archive_manifest_admitted(
    stage_valid: bool,
    state: u8,
    confirmed: bool,
    cleanup_ms: i64,
    reference: &[u8],
    digest: &[u8],
    size: i64,
    limit: u64,
) -> bool {
    stage_valid
        && checkpoint_archive_lifecycle_valid(state, confirmed, cleanup_ms)
        && size >= 0
        && checkpoint_archive_digest_and_size_valid(reference, digest, size as u64, limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures checkpoint_archive_object_key_rule(owner, id, key@)
))]
pub fn checkpoint_archive_object_key(owner: &str, id: &str) -> String {
    let mut key = "cma/checkpoints/".to_owned();
    key.push_str(owner);
    key.push_str("/");
    key.push_str(id);
    key.push_str(".cma");
    key
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CheckpointArchiveLookup<'a> {
    pub sandbox_id: &'a str,
    pub object_reference: &'a str,
    pub state: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(filter =>
    ensures checkpoint_archive_lookup_rule(sandbox_id, object_reference, filter)
))]
pub fn checkpoint_archive_published_lookup<'a>(
    sandbox_id: &'a str,
    object_reference: &'a str,
) -> CheckpointArchiveLookup<'a> {
    CheckpointArchiveLookup {
        sandbox_id,
        object_reference,
        state: "published",
    }
}
