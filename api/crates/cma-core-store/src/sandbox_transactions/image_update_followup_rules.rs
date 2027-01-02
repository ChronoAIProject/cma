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

/// Rule — A conflict, a busy lifecycle and a spend stop have their own names. Every other refusal is an error.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures followup_refusal_rule(conflict, busy, budget, refusal)))]
pub fn followup_refusal(conflict: bool, busy: bool, budget: bool) -> FollowupRefusal {
    if conflict {
        FollowupRefusal::Conflict
    } else if busy {
        FollowupRefusal::LifecycleBusy
    } else if budget {
        FollowupRefusal::Budget
    } else {
        FollowupRefusal::Other
    }
}

/// Why a started admission was not staged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageFailure<D> {
    Driver(D),
    Refused(FollowupRefusal),
}

/// Rule — A transaction that never started stays apart from a started one. Only the driver's own error can be transient, and a refusal keeps its name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires staged matches Err(error) ==> crate::rules::answers_one_result_to(transient, error),
        staged matches Ok(Err(StageFailure::Driver(error))) ==> crate::rules::answers_one_result_to(transient, error),
    ensures staged_result_rule(staged, transient, result)
))]
pub fn staged_result<S, D>(
    staged: Result<Result<Option<S>, StageFailure<D>>, D>,
    transient: impl FnOnce(D) -> bool,
) -> FollowupResult {
    match staged {
        Err(error) => FollowupResult::StartFailed {
            transient: transient(error),
        },
        Ok(Err(StageFailure::Driver(error))) => FollowupResult::StageFailed {
            transient: transient(error),
        },
        Ok(Err(StageFailure::Refused(refusal))) => FollowupResult::StageRefused(refusal),
        Ok(Ok(None)) => FollowupResult::NotPending,
        Ok(Ok(Some(_))) => FollowupResult::Staged,
    }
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
