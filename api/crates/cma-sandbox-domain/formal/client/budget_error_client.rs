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

pub fn check_budget_error_message() {
    use cma_sandbox_domain::budget_error::BudgetError;

    let turn = BudgetError::TurnExhausted.message();
    let policy = BudgetError::InvalidPolicy.message();
    let ghost exact = turn@ == "turn budget is exhausted"@ && policy@ == "budget policy is invalid"@;
    assert(exact); // checks budget_error_message_rule with budget_error_client::check_budget_error_message in budget_error_boundary::each_budget_refusal_keeps_its_texts
}

pub fn check_budget_error_guidance() {
    use cma_sandbox_domain::budget_error::BudgetError;

    let turn = BudgetError::TurnExhausted.guidance();
    let ghost exact = turn@ == "HTTP 402: This turn reached its model budget. Send a new message with a smaller scope after budget is available. Completed work is preserved; this turn will not replay automatically."@;
    assert(exact); // checks budget_error_guidance_rule with budget_error_client::check_budget_error_guidance in budget_error_boundary::each_budget_refusal_keeps_its_texts
}

pub fn check_stored_budget_error() {
    use cma_sandbox_domain::budget_error::*;

    let form = budget_error_form(BudgetError::Unavailable);
    let ghost written = form.0 == 2 && form.1@ == "unavailable"@;
    assert(written); // checks budget_error_form_rule with budget_error_client::check_stored_budget_error in budget_error_boundary::stored_budget_errors_are_unchanged
    let read = stored_budget_error(form.0);
    let none = stored_budget_error(9);
    let ghost exact = read == Some(BudgetError::Unavailable) && none is None;
    assert(exact); // checks stored_budget_error_rule with budget_error_client::check_stored_budget_error in budget_error_boundary::stored_budget_errors_are_unchanged
}
}
