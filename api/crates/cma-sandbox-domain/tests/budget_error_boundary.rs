#[test]
fn budget_errors_preserve_client_codes() {
    use cma_sandbox_domain::budget_error::BudgetError;

    for (error, code) in [
        (BudgetError::OwnerExhausted, "owner_budget_exhausted"),
        (BudgetError::TurnExhausted, "turn_budget_exhausted"),
        (BudgetError::Unavailable, "budget_unavailable"),
        (BudgetError::InvalidPolicy, "budget_unavailable"),
        (BudgetError::PlatformExhausted, "platform_budget_exhausted"),
    ] {
        assert_eq!(error.code(), code);
    }
}
