use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_ledger_error::CommandLedgerError;
use vstd::prelude::*;

verus! {

pub fn check_command_ledger_error_code() {
    let aborted = CommandLedgerError::KnownAborted.code();
    let conflict = CommandLedgerError::Conflict.code();
    let busy = CommandLedgerError::ControlBusy.code();
    let budget = CommandLedgerError::Budget(BudgetError::TurnExhausted).code();
    assert(aborted@ == "agent_command_admission_conflict"@ && conflict@ == aborted@ && busy@ == "response_control_busy"@ && budget@ == "turn_budget_exhausted"@); // checks command_ledger_error_code with command_ledger_error_client::check_command_ledger_error_code in command_claim_request_cases::command_ledger_refusals_keep_their_codes
}

} // verus!
