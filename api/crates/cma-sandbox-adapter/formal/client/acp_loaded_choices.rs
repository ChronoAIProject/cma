//! Independently check the decisions used by the live ACP attachment.
use cma_sandbox_adapter::acp_loaded_choices_rules::{
    after_reload, effort_outcome, model_request, reply_action, restore_plan, retry_plan, ReplyPhase, RetainedPlan,
};
use vstd::prelude::*;

verus! {

fn check_retry() {
    let (model_retry, after_model) = retry_plan(Some(false), true);
    let (effort_retry, after_effort) = retry_plan(Some(true), after_model);
    let (reload_retry, after_reload) = retry_plan(Some(true), after_effort);
    let (missing_retry, after_missing) = retry_plan(None, true);
    assert(!after_effort); // checks retained_choice_retry with acp_loaded_choices::check_retry in hosted::live::acp_loaded_choices::tests::one_retry_is_spent_across_model_effort_and_reload
    assert((model_retry, after_model) == (false, true)
        && effort_retry && !reload_retry && !after_reload
        && (missing_retry, after_missing) == (false, true));
}

fn check_plan(settings: &u64, model: &str, instructions: &str) {
    let no_model = restore_plan(Some((settings, None, true, Some(instructions))), true, true);
    let missing = restore_plan::<u64>(None, true, false);
    let fresh = restore_plan(Some((settings, Some(model), false, None)), false, true);
    let loaded = restore_plan(Some((settings, Some(model), false, None)), true, false);
    let reopened = restore_plan(Some((settings, Some(model), true, Some(instructions))), false, false);
    assert(matches!(no_model, RetainedPlan::Skip { channel_low: true }));
    assert(matches!(missing, RetainedPlan::Skip { channel_low: false }));
    assert(matches!(fresh, RetainedPlan::Restore { choices: false, instructions: None, .. }));
    assert(matches!(loaded, RetainedPlan::Restore { choices: true, .. }));
    assert(match reopened {
        RetainedPlan::Restore { settings: selected, instructions: Some(prompt), .. } =>
            selected == settings && prompt == instructions,
        _ => false,
    });
    assert(match reopened { RetainedPlan::Restore { choices, .. } => choices, _ => false }); // checks retained_choice_plan with acp_loaded_choices::check_plan in hosted::live::acp_loaded_choices::tests::retained_configuration_keeps_the_actual_plan_and_only_a_reload_replaces_it
}

fn check_reload() {
    let keep = after_reload(3u8, None);
    let replace = after_reload(3u8, Some(5u8));
    assert(keep == 3 && replace == 5); // checks retained_choice_reload with acp_loaded_choices::check_reload in hosted::live::acp_loaded_choices::tests::retained_configuration_keeps_the_actual_plan_and_only_a_reload_replaces_it
}

fn check_model_request(model: &str) {
    let skipped = model_request(None);
    let selected = model_request(Some(model));
    assert(skipped is Err && selected is Ok && selected->Ok_0 == model); // checks retained_model_request with acp_loaded_choices::check_model_request in hosted::live::acp_loaded_choices::tests::only_acknowledged_loaded_choices_are_applied
}

fn check_choice_reply() {
    let bad_error = reply_action(ReplyPhase::Model { result_is_object: true }, Some(false));
    let bad_result = reply_action(ReplyPhase::Model { result_is_object: false }, None);
    let model_refused = reply_action(ReplyPhase::Model { result_is_object: true }, Some(true));
    let model_ok = reply_action(ReplyPhase::Model { result_is_object: true }, None);
    let effort_refused = reply_action(ReplyPhase::Effort, Some(true));
    let effort_needs_confirmation = reply_action(ReplyPhase::Effort, None);
    let effort_has_non_object_error = reply_action(ReplyPhase::Effort, Some(false));
    assert(bad_error is Malformed && bad_result is Malformed && model_refused is Refused);
    assert(effort_refused is Refused
        && effort_needs_confirmation is CheckAcknowledgement
        && effort_has_non_object_error is Malformed);
    assert(model_ok is CheckAcknowledgement); // checks retained_choice_reply with acp_loaded_choices::check_choice_reply in hosted::live::acp_loaded_choices::tests::only_acknowledged_loaded_choices_are_applied
}

fn check_effort_outcome() {
    let confirmed = effort_outcome(true);
    let unconfirmed = effort_outcome(false);
    assert(confirmed is Applied && unconfirmed is Unavailable); // checks retained_effort_outcome with acp_loaded_choices::check_effort_outcome in hosted::live::acp_loaded_choices::tests::only_acknowledged_loaded_choices_are_applied
}

}
