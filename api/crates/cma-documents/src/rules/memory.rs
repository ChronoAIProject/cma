use super::{after_cursor, byte_prefix, DocumentError, DocumentShare};
use crate::document_artifacts::BlobDeletion;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("memory_spec.rs");

/// Match the supplied tombstone owner hash before using its document ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_tombstone_owner_result(stored, caller, result)))]
pub fn memory_tombstone_owner(stored: &str, caller: &str) -> Result<(), DocumentError> {
    if stored == caller {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// A present row is eligible for replacement or deletion at its exact owner and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_document_version_result(current, owner, revision, result)))]
pub fn memory_document_version(current: Option<(&str, u64)>, owner: &str, revision: u64) -> bool {
    match current {
        Some((stored_owner, stored_revision)) => {
            stored_owner == owner && stored_revision == revision
        }
        None => false,
    }
}

/// Check exact registered subject membership without case folding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_recipient_registered_result(subjects@, subject, result)))]
pub fn memory_recipient_registered(subjects: &[String], subject: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= subjects.len(),
            !registered_subject_before(subjects@, subject, index as int),
        decreases subjects.len() - index,
    ))]
    while index < subjects.len() {
        if subjects[index].as_str() == subject {
            return true;
        }
        index += 1;
    }
    false
}

/// Match literal UTF-8, including an empty query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_literal_contains_result(subject@, query@, result)))]
pub fn memory_literal_contains(subject: &[u8], query: &[u8]) -> bool {
    if query.is_empty() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(is_prefix(subject@.skip(0), query@));
        }
        return true;
    }
    if query.len() > subject.len() {
        return false;
    }
    let last = subject.len() - query.len();
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant offset <= last + 1,
            last + query.len() == subject.len(),
            query.len() > 0,
            !recipient_match_before(subject@, query@, offset as int),
        decreases last + 1 - offset,
    ))]
    while offset <= last {
        let suffix = &subject[offset..];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(suffix@ =~= subject@.skip(offset as int));
        }
        if byte_prefix(suffix, query) {
            return true;
        }
        offset += 1;
    }
    false
}

/// Distinguish the removal of a stored blob from an idempotent absent key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_blob_removal_result(removed, result)))]
pub fn memory_blob_removal<T>(removed: Option<T>) -> BlobDeletion {
    if removed.is_some() {
        BlobDeletion::Deleted
    } else {
        BlobDeletion::Absent
    }
}

/// A new document ID must be absent from both the live and tombstone maps.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_new_document_result(live, deleted, result)))]
pub fn memory_new_document(live: bool, deleted: bool) -> bool {
    !live && !deleted
}

/// Immutable blob bytes may be written only when absent or already identical.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_blob_write_result(stored, requested@, result)))]
pub fn memory_blob_write(stored: Option<&[u8]>, requested: &[u8]) -> Result<(), DocumentError> {
    if let Some(bytes) = stored {
        if bytes.len() != requested.len() || !byte_prefix(bytes, requested) {
            return Err(DocumentError::Corrupt);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@ =~= requested@);
        }
    }
    Ok(())
}

/// A missing key is unavailable. A hit returns exactly the observed value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_blob_read_result(stored, result)))]
pub fn memory_blob_read<T>(stored: Option<T>) -> Result<T, DocumentError> {
    match stored {
        Some(value) => Ok(value),
        None => Err(DocumentError::Unavailable),
    }
}

/// The shared-only scope excludes the owner even when a direct grant exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_listing_scope_result(owner, shares@, subject, scope, result)))]
pub fn memory_listing_scope(
    owner: &str,
    shares: &[DocumentShare],
    subject: &str,
    scope: Option<&str>,
) -> bool {
    let owned = owner == subject;
    if super::option_text_equal(scope, Some("owned")) {
        return owned;
    }
    if owned {
        return !super::option_text_equal(scope, Some("shared"));
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!(scope is Some && scope->Some_0@ == "owned"@));
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= shares.len(),
            owner@ != subject@,
            !(scope is Some && scope->Some_0@ == "owned"@),
            !memory_granted_before(shares@, subject, index as int),
        decreases shares.len() - index,
    ))]
    while index < shares.len() {
        if shares[index].subject.as_str() == subject {
            return true;
        }
        index += 1;
    }
    false
}

/// Apply the exclusive cursor and the literal normalized title query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_listing_position_result(id@, title@, cursor, search, result)))]
pub fn memory_listing_position(
    id: &[u8],
    title: &[u8],
    cursor: Option<&[u8]>,
    search: Option<&[u8]>,
) -> bool {
    if let Some(cursor) = cursor {
        if !after_cursor(id, cursor) {
            return false;
        }
    }
    match search {
        Some(query) => memory_literal_contains(title, query),
        None => true,
    }
}

/// Keep keys inside the requested prefix and strictly after any supplied cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures memory_blob_position_result(key@, prefix@, cursor, result)))]
pub fn memory_blob_position(key: &[u8], prefix: &[u8], cursor: Option<&[u8]>) -> bool {
    byte_prefix(key, prefix)
        && match cursor {
            Some(cursor) => after_cursor(key, cursor),
            None => true,
        }
}
