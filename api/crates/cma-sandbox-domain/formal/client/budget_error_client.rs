use vstd::prelude::*;

verus! {
pub fn check_budget_error_codes(error: cma_sandbox_domain::budget_error::BudgetError) {
    use cma_sandbox_domain::budget_error::BudgetError;

    let owner = BudgetError::OwnerExhausted.code();
    assert(owner@ == "owner_budget_exhausted"@); // checks budget_error_code_rule with budget_error_client::check_budget_error_codes in budget_errors_preserve_client_codes
    let turn = BudgetError::TurnExhausted.code();
    assert(turn@ == "turn_budget_exhausted"@);
    let unavailable = BudgetError::Unavailable.code();
    let invalid = BudgetError::InvalidPolicy.code();
    assert(unavailable@ == "budget_unavailable"@ && invalid@ == unavailable@);
    let platform = BudgetError::PlatformExhausted.code();
    assert(platform@ == "platform_budget_exhausted"@);

    let code = error.code();
    assert((error is Unavailable || error is InvalidPolicy) ==> code@ == unavailable@);
}
}
