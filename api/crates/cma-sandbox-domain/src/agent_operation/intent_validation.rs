use super::{
    admission::valid_operation_approval_id,
    intent_text::{
        valid_operation_directory, valid_operation_guidance, valid_operation_guidance_history,
    },
    service_origin::{ObservedServiceOrigin, valid_observed_service_origin},
};
use crate::SandboxModelError;
use crate::agent_setting_record::AgentSettings;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("intent_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IntentValidation<'a> {
    Refresh {
        origin: Option<ObservedServiceOrigin<'a>>,
        revision: u64,
        readiness_receipt: &'a str,
        guidance: &'a str,
        previous_guidance: &'a [String],
        settings: &'a AgentSettings,
        working_directory: Option<&'a str>,
    },
    Settings {
        settings: &'a AgentSettings,
        previous: Option<&'a AgentSettings>,
    },
    Payload(&'a str),
    Interrupt,
    Approval(&'a str),
}

/// Apply each retained intent's exact validation and preserve its common refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_intent_validation_rule(input, result)))]
pub fn validate_operation_intent(input: IntentValidation<'_>) -> Result<(), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("agent.operation.intent"); }
    let valid = match input {
        IntentValidation::Refresh {
            origin,
            revision,
            readiness_receipt,
            guidance,
            previous_guidance,
            settings,
            working_directory,
        } => {
            revision > 0
                && valid_observed_service_origin(origin)
                && super::valid_sha256(readiness_receipt)
                && valid_operation_guidance(guidance)
                && valid_operation_guidance_history(previous_guidance)
                && settings.validate().is_ok()
                && valid_operation_directory(working_directory)
        }
        IntentValidation::Settings { settings, previous } => {
            settings.validate().is_ok()
                && match previous {
                    None => true,
                    Some(previous) => previous.validate().is_ok(),
                }
        }
        IntentValidation::Payload(digest) => super::valid_sha256(digest),
        IntentValidation::Interrupt => true,
        IntentValidation::Approval(id) => valid_operation_approval_id(id),
    };
    if valid {
        Ok(())
    } else {
        Err(SandboxModelError::InvalidValue {
            field: "agent.operation.intent",
        })
    }
}
