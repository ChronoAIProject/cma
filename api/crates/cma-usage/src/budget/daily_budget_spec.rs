verus! {

pub open spec fn daily_budget_valuation_matches(ledger: &OwnerBudget, policy: &BudgetPolicy) -> bool {
    match ledger.token_units {
        Some(units) => units@[0] == policy.input_token_units && units@[1] == policy.output_token_units,
        None => false,
    }
}

pub open spec fn daily_available_rule(ledger: &OwnerBudget, policy: &BudgetPolicy, result: Result<u64, BudgetError>) -> bool {
    let charged = ledger.spent as int + ledger.reserved as int;
    let valid = charged <= u64::MAX && (charged == 0 || daily_budget_valuation_matches(ledger, policy));
    match result {
        Ok(available) => valid && if charged <= policy.owner_day_limit {
            available as int + charged == policy.owner_day_limit
        } else {
            available == 0
        },
        Err(error) => error == BudgetError::Unavailable && !valid,
    }
}

pub open spec fn daily_read_plan_rule(policy: Option<&BudgetPolicy>, result: DailyReadPlan<'_>) -> bool {
    match policy {
        Some(active) => result matches DailyReadPlan::Read(supplied) && supplied == active,
        None => result is Disabled,
    }
}

}
