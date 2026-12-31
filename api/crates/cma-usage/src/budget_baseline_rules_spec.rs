verus! {

use crate::budget::valued_units;

pub open spec fn budget_baseline_next_row_rule(seen: u16, next: Option<u16>) -> bool {
    match next {
        Some(next) => next as int == seen as int + 1 && next <= 1024,
        None => seen >= 1024,
    }
}

pub open spec fn budget_baseline_spend_rule(
    policy: &BudgetPolicy, previous: u64, usage: Option<(u64, u64)>, result: Result<u64, BudgetError>,
) -> bool {
    match usage {
        None => result == Ok(previous),
        Some((input, output)) => {
            let total = previous as int + valued_units(policy, input, output);
            match result {
                Ok(spent) => spent as int == total && total <= i64::MAX,
                Err(error) => error == BudgetError::Unavailable && total > i64::MAX,
            }
        }
    }
}

}
