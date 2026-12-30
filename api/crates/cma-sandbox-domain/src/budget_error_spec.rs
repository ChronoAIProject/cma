verus! {
pub open spec fn budget_error_code_rule(error: BudgetError, code: &str) -> bool {
    &&& error is OwnerExhausted ==> code@ == "owner_budget_exhausted"@
    &&& error is TurnExhausted ==> code@ == "turn_budget_exhausted"@
    &&& (error is Unavailable || error is InvalidPolicy) ==> code@ == "budget_unavailable"@
    &&& error is PlatformExhausted ==> code@ == "platform_budget_exhausted"@
}
}
