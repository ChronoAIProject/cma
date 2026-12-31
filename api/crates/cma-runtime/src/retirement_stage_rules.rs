//! Admit and count bytes for detached archive publication.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_stage_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ManifestWriteError {
    FileTooLarge,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_private_directory_rule(mode, owner, effective, allowed)))]
pub fn retirement_private_directory(mode: u32, owner: u32, effective: u32) -> bool {
    owner == effective && mode & 0o077 == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures stage_remaining_bytes_rule(limit, length, remaining)))]
pub fn stage_remaining_bytes(limit: u64, length: u64) -> Option<u64> {
    limit.checked_sub(length)
}

#[cfg_attr(verus_keep_ghost, verus_spec(minimum => ensures manifest_capacity_rule(error, maximum, minimum)))]
pub fn manifest_capacity_error(error: ManifestWriteError, maximum: u64) -> Option<u128> {
    match error {
        ManifestWriteError::FileTooLarge => Some(u128::from(maximum) + 1),
        ManifestWriteError::Other => None,
    }
}

// POSIX mkdirat return values. https://pubs.opengroup.org/onlinepubs/9799919799/functions/mkdir.html
#[cfg_attr(verus_keep_ghost, verus_spec(created => ensures artifact_created_rule(status, created)))]
pub fn artifact_directory_created(status: i32) -> bool {
    status == 0
}
