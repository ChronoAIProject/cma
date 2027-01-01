use cma_sandbox_domain::agent_operation_error::AgentOperationError;
use cma_types::admission::CapacityKind;
use cma_usage::{
    admission::{agent_operation_admission_refusal, AdmissionRefusal},
    budget::BudgetError,
};
use vstd::prelude::*;

verus! {

pub fn check_agent_operation_admission_refusal(budget: BudgetError) {
    let registration = agent_operation_admission_refusal(AdmissionRefusal::Capacity(
        CapacityKind::Registrations,
    ));
    assert(registration matches AgentOperationError::Unavailable(detail) && detail@ == "registration capacity is unavailable"@); // checks agent_operation_admission_refusal_rule with check_agent_operation_admission_refusal in agent_operation_admission_trait_keeps_original_refusals
    let retained = agent_operation_admission_refusal(AdmissionRefusal::Capacity(
        CapacityKind::RetainedHomes,
    ));
    assert(retained matches AgentOperationError::Unavailable(detail) && detail@ == "retained home capacity is unavailable"@);
    let active = agent_operation_admission_refusal(AdmissionRefusal::Capacity(
        CapacityKind::ActiveSessions,
    ));
    assert(active is SessionCapacityUnavailable);
    let paused = agent_operation_admission_refusal(AdmissionRefusal::Paused);
    assert(paused is AdmissionPaused);
    let rejected_budget = agent_operation_admission_refusal(AdmissionRefusal::Budget(budget));
    assert(rejected_budget == AgentOperationError::Budget(budget));
}

}
