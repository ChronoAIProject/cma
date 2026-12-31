//! Limits and spend calculation for bootstrapping owner budgets.

use crate::budget::{BudgetError, BudgetPolicy};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("budget_baseline_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const BUDGET_BASELINE_MAX_ROWS: u16 = 1024;

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures budget_baseline_next_row_rule(seen, next)
))]
pub fn budget_baseline_next_row(seen: u16) -> Option<u16> {
    if seen < BUDGET_BASELINE_MAX_ROWS {
        Some(seen + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures budget_baseline_spend_rule(policy, previous, usage, result)
))]
pub fn budget_baseline_spend(
    policy: &BudgetPolicy,
    previous: u64,
    usage: Option<(u64, u64)>,
) -> Result<u64, BudgetError> {
    let Some((input, output)) = usage else {
        return Ok(previous);
    };
    let value = policy.value_usage(input, output)?;
    let total = previous
        .checked_add(value)
        .ok_or(BudgetError::Unavailable)?;
    if total > i64::MAX as u64 {
        return Err(BudgetError::Unavailable);
    }
    Ok(total)
}
