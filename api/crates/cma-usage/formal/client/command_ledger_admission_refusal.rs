use cma_sandbox_domain::command_ledger_error::CommandLedgerError;
use cma_types::admission::CapacityKind;
use cma_usage::{
    admission::{command_ledger_admission_refusal, AdmissionRefusal},
    budget::BudgetError,
};
use vstd::prelude::*;

verus! {

pub fn check_command_ledger_admission_refusal(budget: BudgetError) {
    let active = command_ledger_admission_refusal(AdmissionRefusal::Capacity(CapacityKind::ActiveSessions));
    let retained = command_ledger_admission_refusal(AdmissionRefusal::Capacity(CapacityKind::RetainedHomes));
    let registration = command_ledger_admission_refusal(AdmissionRefusal::Capacity(CapacityKind::Registrations));
    let paused = command_ledger_admission_refusal(AdmissionRefusal::Paused);
    let rejected_budget = command_ledger_admission_refusal(AdmissionRefusal::Budget(budget));
    assert(active == CommandLedgerError::SessionCapacityUnavailable && retained == CommandLedgerError::Unavailable && registration == retained && paused == CommandLedgerError::AdmissionPaused && rejected_budget == CommandLedgerError::Budget(budget)); // checks command_ledger_admission_refusal_rule with command_ledger_admission_refusal::check_command_ledger_admission_refusal in command_ledger_admission_trait_keeps_original_refusals
}

} // verus!
