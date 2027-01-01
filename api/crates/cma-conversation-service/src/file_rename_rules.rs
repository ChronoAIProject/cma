#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_rename_rules_spec.rs");

// Rule — A rename reaches destination validation only if enabled for this service.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures file_rename_enabled_rule(enabled, allowed)))]
pub fn file_rename_enabled(enabled: bool) -> bool {
    let allowed = enabled;
    allowed
}

use crate::relay_auth_rules::relay_nonce_prefix;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameRejection {
    NameTaken,
    DirectoryPermission,
    Delegate,
}

// Rule — Preserve the two exact adapter rejection prefixes and defer every other detail to the existing error mapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_rename_rejection_rule(detail, result)))]
pub fn file_rename_rejection(detail: &str) -> RenameRejection {
    if relay_nonce_prefix(detail.as_bytes(), "file_name_taken:".as_bytes()) {
        RenameRejection::NameTaken
    } else if relay_nonce_prefix(detail.as_bytes(), "filesystem_permission:".as_bytes()) {
        RenameRejection::DirectoryPermission
    } else {
        RenameRejection::Delegate
    }
}
