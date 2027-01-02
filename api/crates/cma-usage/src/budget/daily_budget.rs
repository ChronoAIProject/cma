use super::{BudgetError, BudgetPolicy, OwnerBudget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("daily_budget_spec.rs");

#[cfg(test)]
mod tests;

pub struct OwnerDailyBudget {
    pub limit: u64,
    pub available: Option<u64>,
    pub reset_at: u64,
}

// formal: core — Jiff and time resolve the accounting day and next reset. | budget::daily_budget::daily_available
pub fn owner_daily_budget_view(
    ledger: Option<OwnerBudget>,
    policy: &BudgetPolicy,
    now: u64,
) -> Result<OwnerDailyBudget, BudgetError> {
    let available = match ledger {
        Some(mut ledger) => {
            ledger.advance(policy, now)?;
            Some(daily_available(&ledger, policy)?)
        }
        None => None,
    };
    Ok(OwnerDailyBudget {
        limit: policy.owner_day_limit,
        available,
        reset_at: policy.next_reset_at(now)?,
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures daily_available_rule(ledger, policy, result)))]
pub fn daily_available(ledger: &OwnerBudget, policy: &BudgetPolicy) -> Result<u64, BudgetError> {
    let Some(charged) = ledger.spent.checked_add(ledger.reserved) else {
        return Err(BudgetError::Unavailable);
    };
    if charged > 0 {
        match ledger.token_units {
            Some(units)
                if units[0] == policy.input_token_units
                    && units[1] == policy.output_token_units => {}
            _ => return Err(BudgetError::Unavailable),
        }
    }
    if charged >= policy.owner_day_limit {
        Ok(0)
    } else {
        Ok(policy.owner_day_limit - charged)
    }
}

/// The accounting read only runs when the Platform snapshot supplies an owner policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DailyReadPlan<'a> {
    Disabled,
    Read(&'a BudgetPolicy),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures daily_read_plan_rule(policy, result)))]
pub fn daily_read_plan(policy: Option<&BudgetPolicy>) -> DailyReadPlan<'_> {
    match policy {
        Some(policy) => DailyReadPlan::Read(policy),
        None => DailyReadPlan::Disabled,
    }
}
