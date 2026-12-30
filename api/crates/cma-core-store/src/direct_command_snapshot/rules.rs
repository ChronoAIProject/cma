#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RowPlan {
    pub rows: usize,
    pub batch: u32,
    pub tail: Option<usize>,
}

// Rule — The segmented snapshot ends in one raw tail row and must detect one extra row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_row_plan_rule(segmented, result)))]
pub fn row_plan(segmented: bool) -> RowPlan {
    if segmented {
        RowPlan {
            rows: 23,
            batch: 24,
            tail: Some(22),
        }
    } else {
        RowPlan {
            rows: 13,
            batch: 14,
            tail: None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotFacts {
    pub account_deletion: bool,
    pub outer_claim: bool,
    pub existing_command: bool,
    pub explicit_policy: bool,
    pub active_share: bool,
    pub agent: bool,
    pub worktree: bool,
    pub workspace: bool,
    pub sandbox: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Admission {
    AccountDeletion,
    Fallback,
    Eligible,
}

// Rule — Account deletion takes precedence over any replay, policy, share or ancestry evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_snapshot_admission_rule(facts, result)))]
pub fn snapshot_admission(facts: SnapshotFacts) -> Admission {
    if facts.account_deletion {
        return Admission::AccountDeletion;
    }
    if facts.outer_claim
        || facts.existing_command
        || facts.explicit_policy
        || facts.active_share
        || !facts.agent
        || !facts.worktree
        || !facts.workspace
        || !facts.sandbox
    {
        Admission::Fallback
    } else {
        Admission::Eligible
    }
}

// Rule — An empty queue result represents zero. A supplied count must fit the original signed value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_waiting_rule(empty, count, result)))]
pub fn waiting(empty: bool, count: Option<i64>) -> Option<u64> {
    if empty {
        return Some(0);
    }
    match count {
        Some(count) if count >= 0 => Some(count as u64),
        _ => None,
    }
}
