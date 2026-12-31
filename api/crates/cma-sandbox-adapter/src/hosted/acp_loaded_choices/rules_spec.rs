verus! {

pub open spec fn retained_choice_retry(
    error_is_object: Option<bool>, before: bool, result: (bool, bool),
) -> bool {
    &&& result.0 == (before && error_is_object == Some(true))
    &&& result.1 == (before && error_is_object != Some(true))
}

pub open spec fn retained_choice_plan<Settings>(
    input: Option<(&Settings, Option<&str>, bool, Option<&str>)>,
    loaded: bool, channel: bool, result: RetainedPlan<'_, Settings>,
) -> bool {
    match input {
        Some((settings, Some(_), reopened, instructions)) => match result {
            RetainedPlan::Restore { settings: selected, choices, instructions: prompt } => {
                &&& selected == settings
                &&& choices == (loaded || reopened)
                &&& prompt == instructions
            },
            RetainedPlan::Skip { .. } => false,
        },
        _ => match result {
            RetainedPlan::Skip { channel_low } => channel_low == channel,
            RetainedPlan::Restore { .. } => false,
        },
    }
}

pub open spec fn retained_choice_reload<T>(current: T, reloaded: Option<T>, result: T) -> bool {
    &&& (reloaded is Some ==> result == reloaded->Some_0)
    &&& (reloaded is None ==> result == current)
}

pub open spec fn retained_model_request(
    model: Option<&str>, result: Result<&str, ()>,
) -> bool {
    &&& (model is None) == (result is Err)
    &&& (model is Some) ==> (result is Ok && result->Ok_0 == model->Some_0)
}

pub open spec fn retained_choice_reply(
    phase: ReplyPhase, error_is_object: Option<bool>, result: ChoiceReply,
) -> bool {
    let object_error = error_is_object == Some(true);
    let malformed = error_is_object is Some
        || matches!(phase, ReplyPhase::Model { result_is_object: false });
    &&& (result is Refused) == object_error
    &&& (result is Malformed) == (!object_error && malformed)
    &&& (result is CheckAcknowledgement) == (!object_error && !malformed)
}

pub open spec fn retained_effort_outcome(confirmed: bool, result: EffortOutcome) -> bool {
    (result is Applied) == confirmed
}

}
