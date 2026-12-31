use cma_usage::{budget::{BudgetError, BudgetPolicy, OwnerBudget}, daily_available, daily_read_plan, DailyReadPlan};
use vstd::prelude::*;

verus! {

pub fn check_daily_available(policy: &BudgetPolicy, ledger: &OwnerBudget, different: &OwnerBudget)
    requires
        policy.owner_day_limit == 100, policy.input_token_units == 2, policy.output_token_units == 3,
        ledger.spent == 20, ledger.reserved == 5,
        ledger.token_units matches Some(units) && units@[0] == 2 && units@[1] == 3,
        different.spent == 20, different.reserved == 5, different.token_units.is_none(),
{
    let amount = daily_available(ledger, policy);
    assert(amount == Ok(75u64)); // checks daily_available_rule as daily_available_units with check_daily_available in budget::daily_budget::tests::bounded_owner_view_preserves_valuation_and_rollover
    let refused = daily_available(different, policy);
    assert(refused == Err(BudgetError::Unavailable));
}

pub fn check_exhausted_and_overflow(policy: &BudgetPolicy, exhausted: &OwnerBudget, overflow: &OwnerBudget)
    requires
        policy.owner_day_limit == 100, policy.input_token_units == 2, policy.output_token_units == 3,
        exhausted.spent == 96, exhausted.reserved == 5,
        exhausted.token_units matches Some(units) && units@[0] == 2 && units@[1] == 3,
        overflow.spent == u64::MAX, overflow.reserved == 1,
{
    let capped = daily_available(exhausted, policy);
    assert(capped == Ok(0u64));
    let invalid = daily_available(overflow, policy);
    assert(invalid == Err(BudgetError::Unavailable));
}

pub fn check_daily_read_policy(policy: &BudgetPolicy) {
    let active = daily_read_plan(Some(policy));
    assert(active matches DailyReadPlan::Read(selected) && selected == policy);
    let inactive = daily_read_plan(None);
    assert(inactive is Disabled); // checks daily_read_plan_rule as daily_read_policy with check_daily_read_policy in budget::daily_budget::tests::owner_read_requires_policy_and_keeps_its_exact_fields
}

}
