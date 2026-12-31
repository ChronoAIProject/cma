//! Decide how a retained image update continues after its Revive.

use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("image_update_followup_rules_spec.rs");

/// Bounded retries for transient transaction failures only.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const TRANSIENT_ATTEMPTS: usize = 3;

/// Rule — A continuation names the member that will own the operation.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures followup_member_named_rule(member, named)))]
pub fn followup_member_named(member: &str) -> bool {
    !member.is_empty()
}

/// Rule — Only an Active Sandbox continues the target recorded on its row.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures followup_target_rule(status, target, pending)))]
pub fn followup_target(status: SandboxStatus, target: Option<&str>) -> Option<&str> {
    match status {
        SandboxStatus::Active => target,
        _ => None,
    }
}

/// The stored receiver epoch, before its sign is judged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredOwnerEpoch {
    Missing,
    Signed(i64),
    Other,
}

/// Rule — A row without an epoch counts as epoch one. A stored epoch must be positive.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures followup_owner_epoch_rule(stored, epoch)))]
pub fn followup_owner_epoch(stored: StoredOwnerEpoch) -> Option<u64> {
    match stored {
        StoredOwnerEpoch::Missing => Some(1),
        StoredOwnerEpoch::Signed(epoch) if epoch > 0 => Some(epoch as u64),
        _ => None,
    }
}

/// Rule — A transient failure starts at most three attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures followup_attempt_rule(started, allowed)))]
pub fn followup_may_attempt(started: usize) -> bool {
    started < TRANSIENT_ATTEMPTS
}

/// The reason of a refused admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowupRefusal {
    Conflict,
    LifecycleBusy,
    Budget,
    Other,
}

/// One result of the start, the admission or the commit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowupResult {
    StartFailed { transient: bool },
    NotPending,
    Staged,
    StageFailed { transient: bool },
    StageRefused(FollowupRefusal),
    Committed,
    CommitAborted,
    CommitUnknown,
    CommitUnresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowupNext {
    Commit,
    Complete,
    Confirm,
    NotPending,
    Defer,
    Retry,
    Refuse,
}

/// Rule — Retry only a transient failure with a known abort. Leave the target on the row while other work, a spend stop or another writer holds the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures followup_next_rule(result, next)))]
pub fn followup_next(result: FollowupResult) -> FollowupNext {
    match result {
        FollowupResult::Staged => FollowupNext::Commit,
        FollowupResult::Committed => FollowupNext::Complete,
        FollowupResult::CommitUnknown => FollowupNext::Confirm,
        FollowupResult::NotPending => FollowupNext::NotPending,
        FollowupResult::CommitAborted => FollowupNext::Retry,
        FollowupResult::StartFailed { transient } | FollowupResult::StageFailed { transient } => {
            if transient {
                FollowupNext::Retry
            } else {
                FollowupNext::Refuse
            }
        }
        FollowupResult::StageRefused(refusal) => match refusal {
            FollowupRefusal::Conflict
            | FollowupRefusal::LifecycleBusy
            | FollowupRefusal::Budget => FollowupNext::Defer,
            FollowupRefusal::Other => FollowupNext::Refuse,
        },
        FollowupResult::CommitUnresolved => FollowupNext::Refuse,
    }
}

/// Rule — A started transaction without a staged update is aborted before the caller continues.
#[cfg_attr(verus_keep_ghost, verus_spec(aborts => ensures followup_aborts_rule(result, aborts)))]
pub fn followup_aborts(result: FollowupResult) -> bool {
    matches!(
        result,
        FollowupResult::NotPending
            | FollowupResult::StageFailed { .. }
            | FollowupResult::StageRefused(_)
    )
}
