use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_failure_code::{
    command_failure_from_budget, command_failure_from_ordinal, command_failure_wire_form, CommandFailureCode,
};
use vstd::prelude::*;

verus! {

pub fn check_command_budget_error() {
    let owner = CommandFailureCode::OwnerBudgetExhausted.budget_error();
    let policy = CommandFailureCode::BudgetUnavailable.budget_error();
    let missing = CommandFailureCode::CredentialSetupRequired.budget_error();
    assert(owner == Some(BudgetError::OwnerExhausted) && policy == Some(BudgetError::Unavailable) && missing is None); // checks command_budget_error_rule with command_failure_code_client::check_command_budget_error in command_failure_code::command_failures_keep_exact_budget_and_legacy_projections
}

pub fn check_command_from_budget() {
    let invalid = command_failure_from_budget(BudgetError::InvalidPolicy);
    let missing = command_failure_from_budget(BudgetError::Unavailable);
    let exceeded = command_failure_from_budget(BudgetError::TurnExhausted);
    assert(invalid is BudgetUnavailable && missing is BudgetUnavailable && exceeded is TurnBudgetExhausted); // checks command_from_budget_rule with command_failure_code_client::check_command_from_budget in command_failure_code::command_failures_keep_exact_budget_and_legacy_projections
}

pub fn check_command_legacy_code() {
    let prerequisite = CommandFailureCode::CredentialSetupRequired.legacy_code();
    let runtime = CommandFailureCode::RuntimeLost.legacy_code();
    let capacity = CommandFailureCode::SessionCapacityUnavailable.legacy_code();
    assert(prerequisite is ExecutionFailed && runtime is RuntimeLost && capacity is ExecutionFailed); // checks command_legacy_code_rule with command_failure_code_client::check_command_legacy_code in command_failure_code::command_failures_keep_exact_budget_and_legacy_projections
}

pub fn check_command_failure_wire() {
    let first = command_failure_wire_form(CommandFailureCode::QueueTimeout);
    let last = command_failure_wire_form(CommandFailureCode::SessionCapacityUnavailable);
    assert(first.0 == 0 && first.1@ == "queue_timeout"@ && last.0 == 15 && last.1@ == "session_capacity_unavailable"@); // checks command_failure_wire_rule with command_failure_code_client::check_command_failure_wire in command_failure_code::stored_command_failure_forms_match_the_legacy_codec
}

pub fn check_stored_command_failure() {
    let first = command_failure_from_ordinal(0);
    let last = command_failure_from_ordinal(15);
    let none = command_failure_from_ordinal(16);
    assert(first == Some(CommandFailureCode::QueueTimeout) && last == Some(CommandFailureCode::SessionCapacityUnavailable) && none is None); // checks stored_command_failure_rule with command_failure_code_client::check_stored_command_failure in command_failure_code::stored_command_failure_forms_match_the_legacy_codec
}

}
