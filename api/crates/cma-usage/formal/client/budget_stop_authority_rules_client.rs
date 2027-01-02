use cma_usage::{budget::{BudgetError, Closure, ClosureReason}, budget_stop_authority_rules::*,
    budget_transition_rules::BudgetTransitionCommit};
use vstd::prelude::*;

verus! {
pub fn signed_revision_only_matters_after_a_retained_spend_stop() {
    let warning = Closure { reason: ClosureReason::SpendWarning, since: 120, settings_revision: 7, committed_at_entry: 71 };
    let stop = Closure { reason: ClosureReason::SpendStop, since: 121, settings_revision: 7, committed_at_entry: 81 };
    let warnings = [warning];
    let stopped = [stop];
    let absent = budget_stop_settings_fence(Some((&warnings, 8)), u64::MAX);
    let fenced = budget_stop_settings_fence(Some((&stopped, 8)), 19);
    let invalid = budget_stop_settings_fence(Some((&stopped, 8)), u64::MAX);
    proof {
        assert forall |i: int| 0 <= i < warnings@.len() implies !(#[trigger] warnings@[i].reason is SpendStop) by {
            assert(i == 0);
        }
        assert(!budget_stop_retained(warnings@));
        assert(stopped@[0].reason is SpendStop);
        assert(budget_stop_retained(stopped@));
    }
    assert(absent is NoStop && (fenced matches BudgetStopSettingsFence::Write { settings, period } && settings == 19 && period == 8) && invalid is Unavailable); // checks budget_stop_settings_fence_rule as budget_stop_settings_fence with budget_stop_authority_rules::signed_revision_only_matters_after_a_retained_spend_stop in budget_stop_authority_boundary::only_a_retained_stop_can_fence_the_settings_revision
}

pub fn an_uncertain_commit_never_requests_a_stop_retry() {
    let committed = budget_stop_receipt_commit(BudgetTransitionCommit::Committed);
    let retry = budget_stop_receipt_commit(BudgetTransitionCommit::Retry);
    let unknown = budget_stop_receipt_commit(BudgetTransitionCommit::Unknown);
    let failed = budget_stop_receipt_commit(BudgetTransitionCommit::Failed);
    assert(committed is Recorded && retry is Retry && unknown is Unavailable && failed is Unavailable); // checks budget_stop_receipt_commit_rule as budget_stop_receipt_commit with budget_stop_authority_rules::an_uncertain_commit_never_requests_a_stop_retry in budget_stop_authority_boundary::only_a_confirmed_retry_commit_starts_again
}

pub fn only_the_enabled_policy_and_its_revision_reach_the_period_read() {
    let missing = budget_stop_enabled_policy::<u8>(None);
    let disabled = budget_stop_enabled_policy::<u8>(Some((None, 9)));
    let enabled = budget_stop_enabled_policy(Some((Some(17u8), 9)));
    assert(missing.is_none() && disabled.is_none() && enabled == Some((17u8, 9u64))); // checks budget_stop_enabled_policy_rule as budget_stop_enabled_policy with budget_stop_authority_rules::only_the_enabled_policy_and_its_revision_reach_the_period_read in budget_stop_authority_boundary::a_policy_read_preserves_the_exact_enabled_snapshot
}

pub fn settings_match_precedes_validation_of_the_original_period_revision() {
    let missing = budget_stop_period_fence(0, u64::MAX);
    let too_many = budget_stop_period_fence(2, 8);
    let invalid = budget_stop_period_fence(1, u64::MAX);
    let fenced = budget_stop_period_fence(1, 8);
    assert(missing is NoStop && too_many is NoStop && invalid is Unavailable && (fenced matches BudgetStopPeriodFence::Write(revision) && revision == 8)); // checks budget_stop_period_fence_rule as budget_stop_period_fence with budget_stop_authority_rules::settings_match_precedes_validation_of_the_original_period_revision in budget_stop_authority_boundary::period_fence_requires_exactly_one_settings_match
}

pub fn a_receipt_only_carries_platform_exhausted_after_both_fences() {
    let no_receipt = budget_stop_receipt_reason(false);
    let receipt = budget_stop_receipt_reason(true);
    assert(no_receipt.is_none() && receipt == Some(BudgetError::PlatformExhausted)); // checks budget_stop_receipt_reason_rule as budget_stop_receipt_reason with budget_stop_authority_rules::a_receipt_only_carries_platform_exhausted_after_both_fences in budget_stop_authority_boundary::receipt_requires_both_fences_and_pins_the_reason
}

}
