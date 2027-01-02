//! Retained platform STOP authority and durable receipt decisions.

use crate::allocated_project_rules::projection_matched;
use crate::budget::{BudgetError, Closure, ClosureReason};
use crate::budget_transition_rules::{budget_transition_signed_revision, BudgetTransitionCommit};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_stop_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetStopSettingsFence {
    NoStop,
    Unavailable,
    Write { settings: i64, period: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures budget_stop_settings_fence_rule(ledger, revision, plan)
))]
pub fn budget_stop_settings_fence(
    ledger: Option<(&[Closure], u64)>,
    revision: u64,
) -> BudgetStopSettingsFence {
    let Some((closures, period)) = ledger else {
        return BudgetStopSettingsFence::NoStop;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= closures.len(), ledger == Some((closures, period)),
            forall |i: int| 0 <= i < index ==> !(#[trigger] closures@[i].reason is SpendStop),
        decreases closures.len() - index,
    ))]
    while index < closures.len() {
        if matches!(closures[index].reason, ClosureReason::SpendStop) {
            return match budget_transition_signed_revision(revision) {
                Some(settings) => BudgetStopSettingsFence::Write { settings, period },
                None => BudgetStopSettingsFence::Unavailable,
            };
        }
        index += 1;
    }
    BudgetStopSettingsFence::NoStop
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetStopReceiptCommit {
    Recorded,
    Retry,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_stop_receipt_commit_rule(commit, result)
))]
pub fn budget_stop_receipt_commit(commit: BudgetTransitionCommit) -> BudgetStopReceiptCommit {
    match commit {
        BudgetTransitionCommit::Committed => BudgetStopReceiptCommit::Recorded,
        BudgetTransitionCommit::Retry => BudgetStopReceiptCommit::Retry,
        BudgetTransitionCommit::Unknown | BudgetTransitionCommit::Failed => {
            BudgetStopReceiptCommit::Unavailable
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(policy =>
    ensures budget_stop_enabled_policy_rule(snapshot, policy)
))]
pub fn budget_stop_enabled_policy<P>(snapshot: Option<(Option<P>, u64)>) -> Option<(P, u64)> {
    match snapshot {
        Some((Some(policy), revision)) => Some((policy, revision)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetStopPeriodFence {
    NoStop,
    Unavailable,
    Write(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures budget_stop_period_fence_rule(settings_matched, revision, plan)
))]
pub fn budget_stop_period_fence(settings_matched: u64, revision: u64) -> BudgetStopPeriodFence {
    if !projection_matched(settings_matched) {
        return BudgetStopPeriodFence::NoStop;
    }
    match budget_transition_signed_revision(revision) {
        Some(revision) => BudgetStopPeriodFence::Write(revision),
        None => BudgetStopPeriodFence::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(reason =>
    ensures budget_stop_receipt_reason_rule(fenced, reason)
))]
pub fn budget_stop_receipt_reason(fenced: bool) -> Option<BudgetError> {
    if fenced {
        Some(BudgetError::PlatformExhausted)
    } else {
        None
    }
}
