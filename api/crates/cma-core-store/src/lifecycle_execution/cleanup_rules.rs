//! Decide how a cleanup restore transaction continues after each result.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cleanup_rules_spec.rs");

/// Rule — Only the expected Sandbox without a reuse cleanup may release its runtime paths.
#[cfg_attr(verus_keep_ghost, verus_spec(released => ensures cleanup_parent_released_rule(same_content, reuse_cleanup, released)))]
pub fn cleanup_parent_released(same_content: bool, reuse_cleanup: bool) -> bool {
    same_content && !reuse_cleanup
}

/// One result of the start, the body or the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupResult {
    StartFailed { transient: bool },
    BodyApplied,
    BodyRefused,
    BodyFailed { transient: bool },
    Committed,
    CommitAborted,
    CommitUnresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupNext {
    Commit,
    Complete,
    Retry,
    Refuse,
}

/// Rule — Only a transient failure with a known abort may run again.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures cleanup_next_rule(result, next)))]
pub fn cleanup_next(result: CleanupResult) -> CleanupNext {
    match result {
        CleanupResult::BodyApplied => CleanupNext::Commit,
        CleanupResult::Committed => CleanupNext::Complete,
        CleanupResult::CommitAborted => CleanupNext::Retry,
        CleanupResult::StartFailed { transient } | CleanupResult::BodyFailed { transient } => {
            if transient {
                CleanupNext::Retry
            } else {
                CleanupNext::Refuse
            }
        }
        CleanupResult::BodyRefused | CleanupResult::CommitUnresolved => CleanupNext::Refuse,
    }
}

/// Rule — Exactly a body that did not apply leaves an open transaction to abort.
#[cfg_attr(verus_keep_ghost, verus_spec(aborts => ensures cleanup_aborts_rule(result, aborts)))]
pub fn cleanup_aborts(result: CleanupResult) -> bool {
    matches!(
        result,
        CleanupResult::BodyRefused | CleanupResult::BodyFailed { .. }
    )
}
