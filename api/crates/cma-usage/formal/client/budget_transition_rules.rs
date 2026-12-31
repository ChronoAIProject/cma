use cma_usage::budget_transition_rules::*;
use vstd::prelude::*;

verus! {
pub fn rejects_unrepresentable_settings_revision() {
    let max = i64::MAX as u64;
    let signed = budget_transition_signed_revision(max);
    let overflow = budget_transition_signed_revision(max + 1);
    assert(signed == Some(i64::MAX) && overflow.is_none()); // checks budget_transition_signed_rule as budget_transition_signed_revision with budget_transition_rules::rejects_unrepresentable_settings_revision in budget_transition_boundary::settings_revision_uses_exact_signed_bson_limit
}

pub fn increment_accepts_the_last_legal_successor() {
    let max = i64::MAX as u64;
    let last = budget_transition_next_revision(max - 1, Some(true));
    let root_only = budget_transition_next_revision(8, None);
    let overflow = budget_transition_next_revision(max, None);
    let missed = budget_transition_next_revision(max, Some(false));
    assert((last matches BudgetTransitionRevision::Advance(value) && value == max) && (root_only matches BudgetTransitionRevision::Advance(value) && value == 9) && overflow is Unavailable && missed is Stale); // checks budget_transition_successor_rule as budget_transition_next_revision with budget_transition_rules::increment_accepts_the_last_legal_successor in budget_transition_boundary::ledger_revision_advances_once_within_signed_bson_limit
}

pub fn period_write_carries_the_original_compare_revision() {
    let empty = budget_transition_period_write(None);
    let existing = budget_transition_period_write(Some(7));
    let overflow = budget_transition_period_write(Some(i64::MAX as u64 + 1));
    assert(empty is Insert && (existing matches BudgetTransitionPeriodWrite::Replace(old) && old == 7) && overflow is Unavailable); // checks budget_transition_period_rule as budget_transition_period_write with budget_transition_rules::period_write_carries_the_original_compare_revision in budget_transition_boundary::period_write_distinguishes_insert_and_exact_replace
}

pub fn settings_match_binds_the_original_counter_snapshot() {
    let missing = budget_transition_counter_fence(0, Some(17u8));
    let multiple = budget_transition_counter_fence(2, Some(17u8));
    let plain = budget_transition_counter_fence::<u8>(1, None);
    let distributed = budget_transition_counter_fence(1, Some(17u8));
    assert(missing is Stale && multiple is Stale && plain is Ready && (distributed matches BudgetTransitionCounterFence::Fence(snapshot) && snapshot == 17)); // checks budget_transition_fence_rule as budget_transition_counter_fence with budget_transition_rules::settings_match_binds_the_original_counter_snapshot in budget_transition_boundary::settings_match_controls_the_counter_fence
}

pub fn only_a_written_transition_commits() {
    let written = budget_transition_effect::<u8>(Ok(true));
    let stale = budget_transition_effect::<u8>(Ok(false));
    let failure = budget_transition_effect(Err(17u8));
    assert(written is Commit && stale is AbortStale && (failure matches BudgetTransitionEffect::AbortError(error) && error == 17)); // checks budget_transition_effect_rule as budget_transition_effect with budget_transition_rules::only_a_written_transition_commits in budget_transition_boundary::only_a_successful_fenced_write_commits
}

pub fn an_aborted_driver_error_can_return_stale() {
    let duplicate = budget_transition_aborted_error(false, true);
    let transient = budget_transition_aborted_error(true, false);
    let other = budget_transition_aborted_error(false, false);
    assert(duplicate == Some(false) && transient == Some(false) && other.is_none()); // checks budget_transition_aborted_error_rule as budget_transition_aborted_error with budget_transition_rules::an_aborted_driver_error_can_return_stale in budget_transition_boundary::retryable_write_failures_return_stale_after_abort
}

pub fn uncertain_commit_is_unavailable() {
    let committed = budget_transition_commit_result(BudgetTransitionCommit::Committed);
    let retry = budget_transition_commit_result(BudgetTransitionCommit::Retry);
    let uncertain = budget_transition_commit_result(BudgetTransitionCommit::Unknown);
    let failed = budget_transition_commit_result(BudgetTransitionCommit::Failed);
    assert(committed == Some(true) && retry == Some(false) && uncertain.is_none() && failed.is_none()); // checks budget_transition_commit_rule as budget_transition_commit_result with budget_transition_rules::uncertain_commit_is_unavailable in budget_transition_boundary::unknown_commit_is_not_a_stale_write
}

}
