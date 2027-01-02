use cma_usage::{budget::{BudgetError, BudgetPolicy}, budget_baseline_rules::*};
use vstd::prelude::*;

verus! {
pub fn the_1025th_agent_never_reaches_decode() {
    let last = budget_baseline_next_row(1023);
    let over = budget_baseline_next_row(1024);
    assert(last == Some(1024) && over.is_none()); // checks budget_baseline_next_row_rule as budget_baseline_next_row with budget_baseline_rules::the_1025th_agent_never_reaches_decode in budget_baseline_boundary::only_1024_retained_agents_can_be_decoded
}

pub fn both_cumulative_token_counts_are_charged(policy: &BudgetPolicy)
    requires policy.input_token_units == 3, policy.output_token_units == 5,
{
    let signed_max = i64::MAX as u64;
    let booked = budget_baseline_spend(policy, signed_max - 31, Some((2, 5)));
    let overflow = budget_baseline_spend(policy, signed_max - 30, Some((2, 5)));
    let valuation_overflow = budget_baseline_spend(policy, 0, Some((u64::MAX, 0)));
    let absent = budget_baseline_spend(policy, 8, None);
    assert(booked == Ok(signed_max) && overflow == Err(BudgetError::Unavailable) && valuation_overflow == Err(BudgetError::Unavailable) && absent == Ok(8)); // checks budget_baseline_spend_rule as budget_baseline_spend with budget_baseline_rules::both_cumulative_token_counts_are_charged in budget_baseline_boundary::both_observed_prices_contribute_within_the_signed_cap
}

}
