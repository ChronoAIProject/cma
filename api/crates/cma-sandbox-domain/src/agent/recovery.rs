//! The recoveries that an Agent keeps for its replaced Worktrees.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_spec.rs");

/// An Agent keeps at most this many recovered Worktrees.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_WORKTREE_RECOVERIES: usize = 64;

use crate::lease::MajorOpKind;
use crate::status::WorktreeStatus;

/// The four names that an Agent and its Worktrees share.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorktreeOwner<'a> {
    pub agent: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The counters of the Agent, now or when a recovery was admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecoveryCounters {
    pub revision: u64,
    pub log_sequence: u64,
    pub next_fence: u64,
}

/// The failed Worktree as the recovery keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct FailedWorktree<'a> {
    pub agent: Option<&'a str>,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: WorktreeStatus,
    pub revision: u64,
    pub base_commit: &'a str,
}

/// Who asked for the recovery and when, with the results of the other checks about it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecoveryEvidence<'a> {
    pub requester: &'a str,
    pub admitted_at: Option<u64>,
    pub operation: bool,
    pub name: bool,
    pub branch: bool,
    pub open_outcome: bool,
    pub cleanup_debt: bool,
}

/// The operation that starts the successor of the last recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecoveryStartup<'a> {
    pub operation: &'a str,
    pub successor: &'a str,
    pub current: &'a str,
    pub admitted_fence: u64,
}

/// The operation, the failed Worktree and its successor, and whether the recovery is kept with its evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecoveryLink<'a> {
    pub kept: bool,
    pub operation: &'a str,
    pub original: &'a str,
    pub successor: &'a str,
}

// Rule — A recovery keeps a failed Worktree of this Agent with all its evidence, admitted at an earlier revision and fence and no later log row.
#[cfg_attr(verus_keep_ghost, verus_spec(kept => ensures kept_recovery_rule(owner, now, then, failed, evidence, kept)))]
pub fn recovery_is_kept(
    owner: WorktreeOwner<'_>,
    now: RecoveryCounters,
    then: RecoveryCounters,
    failed: FailedWorktree<'_>,
    evidence: RecoveryEvidence<'_>,
) -> bool {
    let assigned = match failed.agent {
        Some(agent) => agent == owner.agent,
        None => false,
    };
    assigned
        && failed.workspace == owner.workspace
        && failed.sandbox == owner.sandbox
        && failed.owner == owner.owner
        && matches!(failed.status, WorktreeStatus::Failed)
        && failed.revision > 0
        && !failed.base_commit.as_bytes().is_empty()
        && 0 < then.revision
        && then.revision < now.revision
        && then.log_sequence <= now.log_sequence
        && 0 < then.next_fence
        && then.next_fence < now.next_fence
        && !evidence.requester.as_bytes().is_empty()
        && evidence.admitted_at.is_some()
        && evidence.operation
        && evidence.name
        && evidence.branch
        && evidence.open_outcome
        && evidence.cleanup_debt
}

/// Whether the recovery at `index` repeats nothing of the earlier ones.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh =>
    requires index < links@.len(),
    ensures fresh <==> fresh_link(links@, index as int),
))]
fn is_fresh(links: &[RecoveryLink<'_>], index: usize) -> bool {
    let link = links[index];
    if link.successor == link.original {
        return false;
    }
    let mut earlier = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            earlier <= index < links@.len(),
            link == links@[index as int],
            link.successor@ != link.original@,
            forall |i: int| 0 <= i < earlier ==> #[trigger] apart(links@[i], link),
        decreases index - earlier,
    ))]
    while earlier < index {
        let previous = links[earlier];
        if previous.operation == link.operation
            || previous.original == link.original
            || previous.original == link.successor
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!apart(links@[earlier as int], link)); }
            return false;
        }
        earlier += 1;
    }
    true
}

// Rule — At most 64 kept recoveries form one chain: each starts at the successor before it, none repeats an operation or returns to a failed Worktree, and the last leads to the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(linked => ensures recovery_chain_rule(links@, current, linked)))]
pub fn recoveries_are_linked(links: &[RecoveryLink<'_>], current: &str) -> bool {
    if links.len() > MAX_WORKTREE_RECOVERIES {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            links@.len() <= 64,
            index <= links@.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] fresh_link(links@, i),
            forall |i: int| 1 <= i < index ==> follows(links@, i),
            forall |i: int| 0 <= i < index ==> (#[trigger] links@[i]).kept,
        decreases links@.len() - index,
    ))]
    while index < links.len() {
        if !links[index].kept || !is_fresh(links, index) {
            return false;
        }
        if index > 0 && links[index - 1].successor != links[index].original {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(!follows(links@, index as int)); }
            return false;
        }
        index += 1;
    }
    links.is_empty() || links[links.len() - 1].successor == current
}

// Rule — A startup belongs to the last recovery when it starts that recovery's successor under a later fence and with its exact operation.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures recovery_startup_rule(last, fence, operation, own)))]
pub fn is_recovery_startup(last: Option<RecoveryStartup<'_>>, fence: u64, operation: &str) -> bool {
    match last {
        Some(last) => {
            last.current == last.successor
                && fence > last.admitted_fence
                && operation == last.operation
        }
        None => false,
    }
}

// Rule — A lease starts the successor of the last recovery only as an Agent start with that startup's fence and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures recovery_lease_rule(kind, last, fence, operation, own)))]
pub fn is_recovery_lease(
    kind: MajorOpKind,
    last: Option<RecoveryStartup<'_>>,
    fence: u64,
    operation: &str,
) -> bool {
    matches!(kind, MajorOpKind::StartAgent) && is_recovery_startup(last, fence, operation)
}
