//! Revision, fence and transaction rules for platform budget writes.

use crate::allocated_project_rules::projection_matched;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_transition_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BudgetTransitionPeriodWrite {
    Insert,
    Replace(i64),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_transition_signed_rule(revision, result)
))]
pub fn budget_transition_signed_revision(revision: u64) -> Option<i64> {
    if revision <= i64::MAX as u64 {
        Some(revision as i64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BudgetTransitionRevision {
    Stale,
    Advance(u64),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_transition_successor_rule(revision, counter_match, result)
))]
pub fn budget_transition_next_revision(
    revision: u64,
    counter_match: Option<bool>,
) -> BudgetTransitionRevision {
    if counter_match == Some(false) {
        return BudgetTransitionRevision::Stale;
    }
    if revision < i64::MAX as u64 {
        BudgetTransitionRevision::Advance(revision + 1)
    } else {
        BudgetTransitionRevision::Unavailable
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures budget_transition_period_rule(expected, plan)
))]
pub fn budget_transition_period_write(expected: Option<u64>) -> BudgetTransitionPeriodWrite {
    match expected {
        None => BudgetTransitionPeriodWrite::Insert,
        Some(revision) => match budget_transition_signed_revision(revision) {
            Some(signed) => BudgetTransitionPeriodWrite::Replace(signed),
            None => BudgetTransitionPeriodWrite::Unavailable,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetTransitionCounterFence<C> {
    Stale,
    Ready,
    Fence(C),
}

#[cfg_attr(verus_keep_ghost, verus_spec(stage =>
    ensures budget_transition_fence_rule(matched, counters, stage)
))]
pub fn budget_transition_counter_fence<C>(
    matched: u64,
    counters: Option<C>,
) -> BudgetTransitionCounterFence<C> {
    if !projection_matched(matched) {
        return BudgetTransitionCounterFence::Stale;
    }
    match counters {
        None => BudgetTransitionCounterFence::Ready,
        Some(counters) => BudgetTransitionCounterFence::Fence(counters),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BudgetTransitionEffect<E> {
    Commit,
    AbortStale,
    AbortError(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures budget_transition_effect_rule(write, effect)
))]
pub fn budget_transition_effect<E>(write: Result<bool, E>) -> BudgetTransitionEffect<E> {
    match write {
        Ok(true) => BudgetTransitionEffect::Commit,
        Ok(false) => BudgetTransitionEffect::AbortStale,
        Err(error) => BudgetTransitionEffect::AbortError(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_transition_aborted_error_rule(transient, duplicate, result)
))]
pub fn budget_transition_aborted_error(transient: bool, duplicate: bool) -> Option<bool> {
    if transient || duplicate {
        Some(false)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BudgetTransitionCommit {
    Committed,
    Retry,
    Unknown,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_transition_commit_rule(commit, result)
))]
pub fn budget_transition_commit_result(commit: BudgetTransitionCommit) -> Option<bool> {
    match commit {
        BudgetTransitionCommit::Committed => Some(true),
        BudgetTransitionCommit::Retry => Some(false),
        BudgetTransitionCommit::Unknown | BudgetTransitionCommit::Failed => None,
    }
}
