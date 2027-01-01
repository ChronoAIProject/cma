use super::acp_choice_refusal::{classify_choice_refusal, RefusalAction};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_loaded_choices_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedPlan<'a, Settings> {
    Skip {
        channel_low: bool,
    },
    Restore {
        settings: &'a Settings,
        choices: bool,
        instructions: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplyPhase {
    Model { result_is_object: bool },
    Effort,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChoiceReply {
    Refused,
    Malformed,
    CheckAcknowledgement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EffortOutcome {
    Applied,
    Unavailable,
}

/// Both the retry action and the budget left for all later calls on this attach.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_retry(error_is_object, before, result)
))]
pub fn retry_plan(error_is_object: Option<bool>, before: bool) -> (bool, bool) {
    match classify_choice_refusal(error_is_object == Some(true), before) {
        RefusalAction::RetryOnce => (true, false),
        RefusalAction::KeepCurrent | RefusalAction::AwaitConfirmation => (false, before),
    }
}

/// The settings view carries the original record, model, reopen flag and Restart instructions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_plan(settings, loaded, channel, result)
))]
pub fn restore_plan<'a, Settings>(
    settings: Option<(&'a Settings, Option<&'a str>, bool, Option<&'a str>)>,
    loaded: bool,
    channel: bool,
) -> RetainedPlan<'a, Settings> {
    if let Some((settings, Some(_), reopened, instructions)) = settings {
        RetainedPlan::Restore {
            settings,
            choices: loaded || reopened,
            instructions,
        }
    } else {
        RetainedPlan::Skip {
            channel_low: channel,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_reload(current, reloaded, result)
))]
pub fn after_reload<T>(current: T, reloaded: Option<T>) -> T {
    match reloaded {
        Some(reloaded) => reloaded,
        None => current,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_model_request(model, result)))]
pub fn model_request(model: Option<&str>) -> Result<&str, ()> {
    match model {
        Some(model) => Ok(model),
        None => Err(()),
    }
}

/// The error observation is absent, an error object, or a present value of another JSON kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_choice_reply(phase, error_is_object, result)
))]
pub fn reply_action(phase: ReplyPhase, error_is_object: Option<bool>) -> ChoiceReply {
    if matches!(error_is_object, Some(true)) {
        return ChoiceReply::Refused;
    }
    if error_is_object.is_some()
        || matches!(
            phase,
            ReplyPhase::Model {
                result_is_object: false
            }
        )
    {
        ChoiceReply::Malformed
    } else {
        ChoiceReply::CheckAcknowledgement
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_effort_outcome(confirmed, result)
))]
pub fn effort_outcome(confirmed: bool) -> EffortOutcome {
    if confirmed {
        EffortOutcome::Applied
    } else {
        EffortOutcome::Unavailable
    }
}
