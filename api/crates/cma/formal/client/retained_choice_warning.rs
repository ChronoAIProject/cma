//! Verify exact attachment identity and the retained preference disposition.
#![feature(proc_macro_hygiene)]

#[path = "../../src/store/retained_choice_warning/rules.rs"]
mod rules;
use rules::{
    applied_revision_from_receipt, confirmation_update, confirms_choice_batch, confirms_choices,
    matches_observation, receipt_tag, records_attempt, restart_receipt_matches,
    ChoiceConfirmation, ChoiceIdentity, ConfirmationUpdate, ObservationOutcome, RestartIdentity,
    RestartSettings,
};
use vstd::prelude::*;
verus! {
fn earlier_refusal_and_later_application(attempt: u64, confirmation: u64)
    requires attempt < confirmation
{
    let reloaded = records_attempt(ObservationOutcome::ModelAndEffortRefused, attempt, Some(confirmation), true);
    let no_reload = records_attempt(ObservationOutcome::ModelAndEffortRefused, attempt, None, true);
    let reload_refused = records_attempt(ObservationOutcome::EffortRefused, attempt, None, false);
    let prior_application = records_attempt(ObservationOutcome::EffortRefused, confirmation, Some(attempt), true);
    assert(!reloaded && no_reload && reload_refused && prior_application);
}
fn attempt_revision_edges() {
    let superseded = records_attempt(ObservationOutcome::ModelAndEffortRefused, 7, Some(8), true);
    let same_revision = records_attempt(ObservationOutcome::EffortRefused, 7, Some(7), true);
    let unpublished = records_attempt(ObservationOutcome::Applied, 7, None, false);
    let published = records_attempt(ObservationOutcome::Applied, 7, None, true);
    let no_attempt = records_attempt(ObservationOutcome::NotAttempted, 7, None, true);
    assert(!superseded && same_revision && !unpublished && published && !no_attempt); // checks attempt_observation with attempt_revision_edges in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}
fn acknowledged_outcome() {
    let applied = receipt_tag(ObservationOutcome::Applied, true);
    let fallback = receipt_tag(ObservationOutcome::ModelAndEffortRefused, true);
    let effort = receipt_tag(ObservationOutcome::EffortRefused, true);
    let legacy = receipt_tag(ObservationOutcome::Applied, false);
    let none = receipt_tag(ObservationOutcome::NotAttempted, true);
    assert(applied is Some && applied->Some_0@ == "applied"@ && fallback is Some && fallback->Some_0@ == "model_and_effort"@ && effort is Some && effort->Some_0@ == "effort"@ && legacy is None && none is None); // checks observation_tag with acknowledged_outcome in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}
fn ownership_and_choices(
    saved: ChoiceIdentity, live: ChoiceIdentity, stored: (&str, &str), current: (&str, &str),
    agent_generation: u64,
) {
    let permitted = matches_observation(saved, live, stored, current, agent_generation);
    let ghost same_attachment = saved.runtime@ == live.runtime@
        && saved.provision_generation == live.provision_generation
        && saved.conversation@ == live.conversation@
        && saved.boot@ == live.boot@
        && saved.operation@ == live.operation@
        && saved.fence == live.fence
        && saved.generation == live.generation;
    let ghost current_agent = saved.generation >= 0 && saved.generation as int == agent_generation as int;
    let ghost unchanged = stored.0@ == current.0@ && stored.1@ == current.1@;
    assert(permitted == (same_attachment && current_agent && unchanged)); // checks observation_identity with ownership_and_choices in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}
fn confirmation_is_execution() {
    let did_configure = confirms_choices(ChoiceConfirmation::Settings, true);
    let prewrite = confirms_choices(ChoiceConfirmation::Settings, false);
    let did_refresh = confirms_choices(ChoiceConfirmation::Context, true);
    let did_other = confirms_choices(ChoiceConfirmation::Other, true);
    assert(did_configure && !prewrite && did_refresh && !did_other); // checks confirmation_effect with confirmation_is_execution in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}

fn restart_identity(fence: u64, prompt: Option<&'static str>) -> (result: RestartIdentity<'static>)
    ensures
        result.agent@ == "agent"@, result.created_at@ == "created"@, result.boot@ == "boot"@,
        result.provision_generation == 14, result.operation@ == "restart"@,
        result.conversation@ == "conversation"@, result.authority_fence == fence,
        result.settings is Some, result.settings->Some_0.model@ == "model"@,
        result.settings->Some_0.effort == 3, result.settings->Some_0.permission == 1,
        result.settings->Some_0.system_prompt == prompt,
{
    RestartIdentity {
        agent: "agent", created_at: "created", boot: "boot", provision_generation: 14,
        operation: "restart", conversation: "conversation", authority_fence: fence,
        settings: Some(RestartSettings {
            model: "model", effort: 3, permission: 1, system_prompt: prompt,
        }),
    }
}

fn check_restart_receipt() {
    let last = restart_receipt_matches(
        restart_identity(8, Some("prompt")), restart_identity(8, Some("prompt")), Some(u64::MAX - 1), u64::MAX, None,
    );
    let overflow = restart_receipt_matches(
        restart_identity(8, None), restart_identity(8, None), Some(u64::MAX), 0, None,
    );
    let displaced = restart_receipt_matches(
        restart_identity(7, None), restart_identity(8, None), Some(4), 5, None,
    );
    let edited_prompt = restart_receipt_matches(
        restart_identity(8, Some("changed")), restart_identity(8, Some("prompt")), Some(4), 5, None,
    );
    let superseded = restart_receipt_matches(
        restart_identity(8, None), restart_identity(8, None), Some(4), 5, Some(0),
    );
    let missing = restart_receipt_matches(
        restart_identity(8, None), restart_identity(8, None), None, 0, None,
    );
    let wrong_generation = restart_receipt_matches(
        restart_identity(8, None), restart_identity(8, None), Some(4), 4, None,
    );
    assert(last && !overflow && !displaced && !edited_prompt && !superseded && !missing && !wrong_generation); // checks restart_receipt with check_restart_receipt in retained_choice_restart_receipt_exact
}

fn check_applied_revision() {
    let zero = applied_revision_from_receipt(Some("applied"), Some(0));
    let max = applied_revision_from_receipt(Some("applied"), Some(i64::MAX));
    let negative = applied_revision_from_receipt(Some("applied"), Some(-1));
    let wrong = applied_revision_from_receipt(Some("effort"), Some(5));
    let missing_tag = applied_revision_from_receipt(None, Some(5));
    let missing_revision = applied_revision_from_receipt(Some("applied"), None);
    assert(zero == Some(0u64) && max == Some(i64::MAX as u64) && negative is None && wrong is None && missing_tag is None && missing_revision is None); // checks applied_revision_receipt with check_applied_revision in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}

fn check_confirmed_batch() {
    let delivered = [(ChoiceConfirmation::Other, true), (ChoiceConfirmation::Context, true)];
    let pending = [(ChoiceConfirmation::Settings, false), (ChoiceConfirmation::Other, true)];
    let empty: [(ChoiceConfirmation, bool); 0] = [];
    let accepted = confirms_choice_batch(&delivered);
    let refused = confirms_choice_batch(&pending);
    let missing = confirms_choice_batch(&empty);
    assert(accepted && !refused && !missing); // checks batch_confirmation with check_confirmed_batch in retained_choice_confirmation_preserves_noop_write_and_explicit_null
}

fn check_confirmation_update() {
    let untouched = confirmation_update(false, Some(5u64));
    let write = confirmation_update(true, Some(7u64));
    let cleared = confirmation_update(true, None::<u64>);
    assert(untouched is NoOp && write == (ConfirmationUpdate::Write { receipt: 7u64 }) && cleared is ClearNull); // checks confirmation_update_rule with check_confirmation_update in retained_choice_confirmation_preserves_noop_write_and_explicit_null
}
}
