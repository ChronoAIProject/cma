#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("private_file_policy_spec.rs");

// POSIX <sys/stat.h> defines S_IRWXG as 0070, S_IRWXO as 0007, S_IWGRP as 0020 and S_IWOTH as 0002.
// https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/sys_stat.h.html

// Rule — A private archive file grants no group or other permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_file_mode_rule(mode, result)))]
pub fn archive_file_mode_allowed(mode: u32) -> bool {
    mode & 0o077 == 0
}

// Rule — Consume no more than the caller's byte limit under the effective owner's UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_owner_size_rule(uid, effective_uid, size, limit, result)))]
pub fn archive_owner_size_allowed(uid: u32, effective_uid: u32, size: u64, limit: u64) -> bool {
    uid == effective_uid && size <= limit
}

// Rule — Publish only through an owned parent without group or other write permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_publication_parent_rule(uid, effective_uid, mode, result)))]
pub fn archive_publication_parent_allowed(uid: u32, effective_uid: u32, mode: u32) -> bool {
    uid == effective_uid && mode & 0o022 == 0
}

// Rule — Reconcile only the complete byte sequence already stored under the evidence name.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures archive_evidence_matches_rule(existing@, proposed@, matches)))]
pub fn archive_evidence_matches(existing: &[u8], proposed: &[u8]) -> bool {
    if existing.len() != proposed.len() {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            existing.len() == proposed.len(),
            index <= existing.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] existing@[i] == proposed@[i],
        decreases existing.len() - index,
    ))]
    while index < existing.len() {
        if existing[index] != proposed[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(existing@ =~= proposed@);
    }
    true
}

// Rule — An observed read may carry every byte through the exact caller's limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_private_read_bound_rule(observed, limit, result)))]
pub fn archive_private_read_bound(observed: usize, limit: usize) -> bool {
    observed <= limit
}

// Read one extra byte so a growing file cannot be mistaken for an exact-length file.
#[cfg_attr(verus_keep_ghost, verus_spec(probe => ensures archive_private_probe_length_rule(limit, probe)))]
pub fn archive_private_probe_length(limit: u64) -> Option<u64> {
    if limit == u64::MAX {
        return None;
    }
    Some(limit + 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures archive_private_file_allowed_rule(mode, uid, effective_uid, size, limit, allowed)))]
pub fn archive_private_file_allowed(mode: u32, uid: u32, effective_uid: u32, size: u64, limit: u64) -> bool {
    archive_file_mode_allowed(mode) && archive_owner_size_allowed(uid, effective_uid, size, limit)
}
