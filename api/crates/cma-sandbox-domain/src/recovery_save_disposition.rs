//! Disposition of retained recovery authority during an ordinary Sandbox save.

use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_save_disposition_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoverySaveDisposition {
    Retiring,
    Preserve,
}

/// Select the ordinary-save exception from successor status and recovery presence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_save_disposition_rule(status, has_recovery, result)))]
pub fn recovery_save_disposition(
    status: SandboxStatus,
    has_recovery: bool,
) -> RecoverySaveDisposition {
    if !has_recovery && matches!(status, SandboxStatus::Retiring | SandboxStatus::Retired) {
        RecoverySaveDisposition::Retiring
    } else {
        RecoverySaveDisposition::Preserve
    }
}

/// A save that preserves recovery authority must also preserve its attempt marker.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures recovery_attempt_equality_rule(current, next, equal)))]
pub fn recovery_attempt_preserved(current: bool, next: bool) -> bool {
    current == next
}
