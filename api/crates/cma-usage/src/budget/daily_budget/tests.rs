use super::*;

fn policy() -> BudgetPolicy {
    BudgetPolicy {
        owner_day_limit: 100,
        turn_limit: 50,
        max_calls_per_turn: 3,
        day_timezone: "UTC".into(),
        input_token_units: 2,
        output_token_units: 3,
        max_unobserved_units: 5,
        usage_timeout_seconds: 30,
    }
}

#[test]
fn bounded_owner_view_preserves_valuation_and_rollover() {
    let policy = policy();
    let missing = owner_daily_budget_view(None, &policy, 86_400).unwrap();
    assert_eq!(
        (missing.limit, missing.available, missing.reset_at),
        (100, None, 172_800)
    );

    let ledger = OwnerBudget {
        day: 0,
        spent: 20,
        reserved: 5,
        token_units: Some([2, 3]),
        day_timezone: Some("UTC".into()),
    };
    let same_day = owner_daily_budget_view(Some(ledger.clone()), &policy, 86_399).unwrap();
    assert_eq!((same_day.available, same_day.reset_at), (Some(75), 86_400));
    let rollover = owner_daily_budget_view(Some(ledger.clone()), &policy, 86_400).unwrap();
    assert_eq!(rollover.available, Some(95));

    let bad_valuation = OwnerBudget {
        token_units: Some([2, 4]),
        ..ledger.clone()
    };
    assert!(matches!(
        owner_daily_budget_view(Some(bad_valuation), &policy, 86_399),
        Err(BudgetError::Unavailable)
    ));
    let no_valuation = OwnerBudget {
        token_units: None,
        ..ledger.clone()
    };
    assert_eq!(
        daily_available(&no_valuation, &policy),
        Err(BudgetError::Unavailable)
    );
    let saturated = OwnerBudget {
        spent: 101,
        ..ledger.clone()
    };
    assert_eq!(daily_available(&saturated, &policy), Ok(0));
    let overflow = OwnerBudget {
        spent: u64::MAX,
        ..ledger
    };
    assert_eq!(
        daily_available(&overflow, &policy),
        Err(BudgetError::Unavailable)
    );
    assert_eq!(daily_available(&OwnerBudget::default(), &policy), Ok(100));
}

#[test]
fn owner_read_requires_policy_and_keeps_its_exact_fields() {
    assert!(matches!(daily_read_plan(None), DailyReadPlan::Disabled));
    let configured = policy();
    let DailyReadPlan::Read(selected) = daily_read_plan(Some(&configured)) else {
        panic!("the owner policy must select the ledger read");
    };
    assert_eq!(selected, &configured);
}
