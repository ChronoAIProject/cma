//! Verify exact attachment identity and the retained preference disposition.

#[path = "../../src/store/retained_choice_warning/rules.rs"]
mod rules;
use rules::{
    confirms_choices, matches_observation, receipt_tag, records_attempt,
    restore_choices_on_native_reopen, ChoiceConfirmation, ChoiceIdentity, ObservationOutcome,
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
    assert(!superseded && same_revision && !unpublished && published && !no_attempt);
}
fn acknowledged_outcome() {
    let applied = receipt_tag(ObservationOutcome::Applied, true);
    let fallback = receipt_tag(ObservationOutcome::ModelAndEffortRefused, true);
    let legacy = receipt_tag(ObservationOutcome::Applied, false);
    let none = receipt_tag(ObservationOutcome::NotAttempted, true);
    assert(applied is Some && applied->Some_0@ == "applied"@ && fallback is Some && fallback->Some_0@ == "model_and_effort"@ && legacy is None && none is None);
}
fn ownership_and_choices() {
    let saved = ChoiceIdentity { runtime: "r", provision_generation: 3, conversation: "c", boot: "b", operation: "a", fence: 2, generation: 4 };
    let live = ChoiceIdentity { runtime: "r", provision_generation: 3, conversation: "c", boot: "b", operation: "z", fence: 2, generation: 4 };
    let matching = matches_observation(saved, saved, ("saved", "high"), ("saved", "high"), 4);
    let replaced = matches_observation(saved, live, ("saved", "high"), ("saved", "high"), 4);
    let edited = matches_observation(saved, saved, ("saved", "high"), ("saved", "low"), 4);
    assert(matching && !replaced && !edited);
}
fn revive_freshness() {
    let first = restore_choices_on_native_reopen(true, false, false);
    let rejoin = restore_choices_on_native_reopen(true, true, false);
    let active = restore_choices_on_native_reopen(true, false, true);
    let old = restore_choices_on_native_reopen(false, false, false);
    assert(first && !rejoin && !active && !old);
}
fn confirmation_is_execution() {
    let did_configure = confirms_choices(ChoiceConfirmation::Settings, true);
    let prewrite = confirms_choices(ChoiceConfirmation::Settings, false);
    let did_refresh = confirms_choices(ChoiceConfirmation::Context, true);
    let did_other = confirms_choices(ChoiceConfirmation::Other, true);
    assert(did_configure && !prewrite && did_refresh && !did_other);
}
}
