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
