verus! {
pub open spec fn budget_error_code_rule(error: BudgetError, code: &str) -> bool {
    &&& error is OwnerExhausted ==> code@ == "owner_budget_exhausted"@
    &&& error is TurnExhausted ==> code@ == "turn_budget_exhausted"@
    &&& (error is Unavailable || error is InvalidPolicy) ==> code@ == "budget_unavailable"@
    &&& error is PlatformExhausted ==> code@ == "platform_budget_exhausted"@
}

pub open spec fn budget_error_message_rule(error: BudgetError, message: &str) -> bool {
    &&& (error is OwnerExhausted) ==> message@ == "owner budget is exhausted"@
    &&& (error is TurnExhausted) ==> message@ == "turn budget is exhausted"@
    &&& (error is Unavailable) ==> message@ == "budget usage is unavailable"@
    &&& (error is InvalidPolicy) ==> message@ == "budget policy is invalid"@
    &&& (error is PlatformExhausted) ==> message@ == "platform spend limit is reached"@
}

pub open spec fn budget_error_guidance_rule(error: BudgetError, guidance: &str) -> bool {
    &&& (error is OwnerExhausted) ==> guidance@ == "HTTP 402: The owner's model budget is exhausted. After the budget is restored or its daily window resets, send a new message to continue. Completed work is preserved; this turn will not replay automatically."@
    &&& (error is TurnExhausted) ==> guidance@ == "HTTP 402: This turn reached its model budget. Send a new message with a smaller scope after budget is available. Completed work is preserved; this turn will not replay automatically."@
    &&& (error is Unavailable || error is InvalidPolicy) ==> guidance@ == "HTTP 402: Model budget accounting is unavailable. After accounting is restored, send a new message to continue. Completed work is preserved; this turn will not replay automatically."@
    &&& (error is PlatformExhausted) ==> guidance@ == "The platform's spend limit for this period does not allow new work right now. Completed work is preserved. After the limit is raised, send a new message to continue; this turn will not replay automatically."@
}

pub open spec fn budget_error_form_rule(error: BudgetError, form: (u32, &str)) -> bool {
    match error {
        BudgetError::OwnerExhausted => form.0 == 0 && form.1@ == "owner_exhausted"@,
        BudgetError::TurnExhausted => form.0 == 1 && form.1@ == "turn_exhausted"@,
        BudgetError::Unavailable => form.0 == 2 && form.1@ == "unavailable"@,
        BudgetError::InvalidPolicy => form.0 == 3 && form.1@ == "invalid_policy"@,
        BudgetError::PlatformExhausted => form.0 == 4 && form.1@ == "platform_exhausted"@,
    }
}

pub open spec fn stored_budget_error_rule(place: u32, error: Option<BudgetError>) -> bool {
    error == match place {
        0 => Some(BudgetError::OwnerExhausted),
        1 => Some(BudgetError::TurnExhausted),
        2 => Some(BudgetError::Unavailable),
        3 => Some(BudgetError::InvalidPolicy),
        4 => Some(BudgetError::PlatformExhausted),
        _ => None::<BudgetError>,
    }
}

} // verus!
