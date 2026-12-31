use super::admission::{operation_approval_id_rule, operation_digest_shape};
use super::intent_text::{operation_directory_rule, operation_guidance_history_rule, operation_guidance_rule};
use super::service_origin::observed_service_origin_rule;
use crate::agent_setting_record::agent_settings_validation_rule;

verus! {

pub open spec fn retained_operation_intent_allowed(input: IntentValidation) -> bool {
    match input {
        IntentValidation::Refresh {
            origin, revision, readiness_receipt, guidance, previous_guidance,
            settings, working_directory,
        } => {
            &&& revision > 0 && observed_service_origin_rule(origin, true)
            &&& operation_digest_shape(readiness_receipt, true)
            &&& operation_guidance_rule(guidance, true)
            &&& operation_guidance_history_rule(previous_guidance@, true)
            &&& agent_settings_validation_rule(settings, Ok(()))
            &&& operation_directory_rule(working_directory, true)
        },
        IntentValidation::Settings { settings, previous } => {
            &&& agent_settings_validation_rule(settings, Ok(()))
            &&& previous is Some ==> agent_settings_validation_rule(previous->Some_0, Ok(()))
        },
        IntentValidation::Payload(digest) => operation_digest_shape(digest, true),
        IntentValidation::Interrupt => true,
        IntentValidation::Approval(id) => operation_approval_id_rule(id, true),
    }
}

pub open spec fn operation_intent_validation_rule(
    input: IntentValidation, result: Result<(), SandboxModelError>,
) -> bool {
    let allowed = retained_operation_intent_allowed(input);
    match result {
        Ok(()) => allowed,
        Err(SandboxModelError::InvalidValue { field }) => !allowed && field@ == "agent.operation.intent"@,
        _ => false,
    }
}

}
