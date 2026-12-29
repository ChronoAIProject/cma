use super::DocumentError;
use crate::document_artifacts::DocumentReclaimState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("creation_custody_spec.rs");

/// Rule — An existing deletion wins over both replay and creation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_admission_result(deleted, result)))]
pub fn creation_admission(deleted: bool) -> Result<(), DocumentError> {
    if deleted {
        Err(DocumentError::NotFound)
    } else {
        Ok(())
    }
}

/// Rule — Return the new view only if insertion succeeded. A lost write must reread the winner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_inserted_result(inserted, view, result)))]
pub fn creation_inserted<T>(inserted: bool, view: T) -> Option<T> {
    if inserted {
        Some(view)
    } else {
        None
    }
}

/// Rule — A lost insert needs the readback of the stored winner before replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_readback_result(stored, result)))]
pub fn creation_readback<T>(stored: Option<T>) -> Result<T, DocumentError> {
    match stored {
        Some(record) => Ok(record),
        None => Err(DocumentError::Unavailable),
    }
}

/// Rule — Only a successful write creates a row. Only the duplicate-key write code is a clean miss.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_insert_result(write, result)))]
pub fn document_insert(write: Result<(), Option<i32>>) -> Result<bool, DocumentError> {
    match write {
        Ok(()) => Ok(true),
        Err(Some(11_000)) => Ok(false),
        Err(_) => Err(DocumentError::Unavailable),
    }
}

/// Rule — A replacement succeeds only for exactly one matched row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_replace_result(matched, result)))]
pub fn document_replace(matched: u64) -> bool {
    matched == 1
}

/// Rule — Preserve uncertainty even when the failed transactional insert reports a duplicate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_insert_miss_result(duplicate, unknown_commit, result)))]
pub fn transaction_insert_miss(duplicate: bool, unknown_commit: bool) -> bool {
    duplicate && !unknown_commit
}

/// Rule — A quota read can expose only the supplied document and its original owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_tombstone_result(stored_id, stored_owner, requested_id, owner_hash, result)))]
pub fn quota_tombstone(
    stored_id: &str,
    stored_owner: &str,
    requested_id: &str,
    owner_hash: &str,
) -> Result<(), DocumentError> {
    if stored_id == requested_id && stored_owner == owner_hash {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

/// Rule — Only the original owner can write a deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_writer_result(stored_owner, expected_owner, result)))]
pub fn deletion_writer(stored_owner: &str, expected_owner: &str) -> Result<(), DocumentError> {
    if stored_owner == expected_owner {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

/// Rule — The stored deletion revision must fit the signed BSON representation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_revision_bound_result(revision, result)))]
pub fn deletion_revision_bound(revision: u64) -> Result<(), DocumentError> {
    if revision > i64::MAX as u64 {
        Err(DocumentError::Capacity)
    } else {
        Ok(())
    }
}

/// Rule — A foreign caller cannot observe the tombstone's obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_tombstone_owner_result(stored_owner, owner_hash, result)))]
pub fn quota_tombstone_owner(stored_owner: &str, owner_hash: &str) -> Result<(), DocumentError> {
    if stored_owner == owner_hash {
        Ok(())
    } else {
        Err(DocumentError::NotFound)
    }
}

/// Rule — Verify the exact recorded deletion before observing its quota slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_obligation_result(exact, result)))]
pub fn deletion_obligation(exact: bool) -> Result<(), DocumentError> {
    if exact {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — A valid recorded slot is pending. An absent slot is released.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reclaim_slot_state_result(slot, result)))]
pub fn reclaim_slot_state(
    slot: Option<Result<(), DocumentError>>,
) -> Result<DocumentReclaimState, DocumentError> {
    match slot {
        None => Ok(DocumentReclaimState::Released),
        Some(Ok(())) => Ok(DocumentReclaimState::Pending),
        Some(Err(error)) => Err(error),
    }
}

/// Rule — A charge key has exactly the object tag, owner, document and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_parts_result(parts@, result)))]
pub fn charge_parts(parts: [Option<&str>; 5]) -> Result<(&str, &str, &str), DocumentError> {
    match (parts[0], parts[1], parts[2], parts[3], parts[4]) {
        (Some(kind), Some(owner), Some(document), Some(digest), None) => {
            if kind != "object" {
                return Err(DocumentError::Corrupt);
            }
            Ok((owner, document, digest))
        }
        _ => Err(DocumentError::Corrupt),
    }
}

/// Rule — The decoded charge must exactly match the reconstructed BSON row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_row_result(exact, result)))]
pub fn charge_row(exact: bool) -> Result<(), DocumentError> {
    if exact {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}
