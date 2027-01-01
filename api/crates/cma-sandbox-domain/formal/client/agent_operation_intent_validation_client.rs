use cma_sandbox_domain::agent_operation::intent_validation::{validate_operation_intent, IntentValidation};
use cma_sandbox_domain::agent_setting_record::AgentSettings;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_operation_intent_validation(previous: &AgentSettings, current: &AgentSettings)
    requires previous.model@.len() == 0,
{
    let result = validate_operation_intent(IntentValidation::Settings {
        settings: current, previous: Some(previous),
    });
    proof { reveal_strlit("agent.operation.intent"); }
    assert(match result { Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.operation.intent"@, _ => false }); // checks operation_intent_validation_rule with agent_operation_intent_validation_client::check_operation_intent_validation in agent_operation_admission::retained_intent_validates_current_previous_and_refusal_priority
}

}
