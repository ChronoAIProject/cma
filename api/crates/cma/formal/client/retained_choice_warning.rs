//! Verify exact attachment identity and the retained preference disposition.
#![feature(proc_macro_hygiene)]

#[path = "../../src/store/retained_choice_warning/rules.rs"]
mod rules;
use rules::{
    applied_revision_from_receipt, choice_advisory_read, choice_attachment_result, choice_codec_result,
    choice_confirmation, choice_receipt_entry, choice_warning, confirmation_update,
    confirms_choice_batch, confirms_choices,
    matches_observation, receipt_tag, records_attempt, restart_receipt_matches,
    ChoiceConfirmation, ChoiceCorrupt, ChoiceIdentity, ChoiceWarning, ConfirmationUpdate, ObservationOutcome, RestartIdentity,
    RestartSettings,
};
use layer2_core::sandbox::{AgentOperationDelivery, AgentOperationKind};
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
    proof { reveal_strlit("applied"); reveal_strlit("model_and_effort"); }
    let applied = receipt_tag(ObservationOutcome::Applied, true);
    let fallback = receipt_tag(ObservationOutcome::ModelAndEffortRefused, true);
    let legacy = receipt_tag(ObservationOutcome::Applied, false);
    let none = receipt_tag(ObservationOutcome::NotAttempted, true);
    assert(applied is Some && applied->Some_0@ == "applied"@ && fallback is Some && fallback->Some_0@ == "model_and_effort"@ && legacy is None && none is None); // checks observation_tag with acknowledged_outcome in retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence
}
fn ownership_and_choices() {
    proof { reveal_strlit("a"); reveal_strlit("z"); reveal_strlit("high"); reveal_strlit("low"); }
    let saved = ChoiceIdentity { runtime: "r", provision_generation: 3, conversation: "c", boot: "b", operation: "a", fence: 2, generation: 4 };
    let live = ChoiceIdentity { runtime: "r", provision_generation: 3, conversation: "c", boot: "b", operation: "z", fence: 2, generation: 4 };
    let matching = matches_observation(saved, saved, ("saved", "high"), ("saved", "high"), 4);
    let replaced = matches_observation(saved, live, ("saved", "high"), ("saved", "high"), 4);
    let edited = matches_observation(saved, saved, ("saved", "high"), ("saved", "low"), 4);
    assert(matching && !replaced && !edited); // checks observation_identity with ownership_and_choices in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
}
fn confirmation_is_execution() {
    let did_configure = confirms_choices(ChoiceConfirmation::Settings, true);
    let prewrite = confirms_choices(ChoiceConfirmation::Settings, false);
    let did_refresh = confirms_choices(ChoiceConfirmation::Context, true);
    let did_other = confirms_choices(ChoiceConfirmation::Other, true);
    assert(did_configure && !prewrite && did_refresh && !did_other); // checks confirmation_effect with confirmation_is_execution in retained_choice_confirmation_preserves_noop_write_and_explicit_null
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

fn check_choice_receipt_entry() {
    let setting = &5u64;
    let stored = choice_receipt_entry(Some(setting), ObservationOutcome::Applied);
    assert(stored matches Some((value, tag)) && value == setting && tag@ == "applied"@); // checks choice_receipt_entry_rule with check_choice_receipt_entry in retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence
    let absent = choice_receipt_entry(None::<&u64>, ObservationOutcome::EffortRefused);
    let unattempted = choice_receipt_entry(Some(setting), ObservationOutcome::NotAttempted);
    assert(absent is None && unattempted is None);
}

fn check_choice_attachment_result() {
    let saved = choice_attachment_result(Ok::<_, u8>(8u64), 7u8);
    assert(saved == Ok(8u64)); // checks choice_attachment_result_rule with check_choice_attachment_result in retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence
    let observed = choice_attachment_result(Err::<u64, _>(9u8), 7u8);
    assert(observed == Err(7u8));
}

fn check_choice_codec_result() {
    proof { reveal_strlit("cannot encode choice"); }
    let error = "cannot encode choice".to_string();
    let observed = choice_codec_result(Err::<u64, _>(error));
    assert(observed matches Err(ChoiceCorrupt(detail)) && detail@ == "cannot encode choice"@); // checks choice_codec_result_rule with check_choice_codec_result in retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence
    let saved = choice_codec_result(Ok(8u64));
    assert(saved == Ok(8u64));
}

fn check_choice_advisory_read() {
    let read = choice_advisory_read(Ok::<_, u8>(8u64));
    assert(read == Some(8u64)); // checks choice_advisory_read_rule with check_choice_advisory_read in retained_choice_warning_is_current_only_for_the_recorded_model_and_attachment
    let malformed = choice_advisory_read(Err::<u64, _>(9u8));
    assert(malformed is None);
}

fn check_choice_warning() {
    proof { reveal_strlit("model_and_effort"); reveal_strlit("effort"); reveal_strlit("applied"); }
    let ordinary = choice_warning(Some("applied"));
    assert(ordinary is None); // checks choice_warning_rule with check_choice_warning in retained_choice_receipt_distinguishes_conflict_corruption_and_legacy_absence
    let both = choice_warning(Some("model_and_effort"));
    let effort = choice_warning(Some("effort"));
    assert(both matches Some(warning) && warning is ModelAndEffort);
    assert(effort matches Some(warning) && warning is Effort);
}

fn check_choice_confirmation() {
    let other = choice_confirmation(AgentOperationKind::SendMessage, AgentOperationDelivery::ExecutionObserved);
    assert(other.0 is Other && other.1); // checks choice_confirmation_rule with check_choice_confirmation in retained_choice_confirmation_preserves_noop_write_and_explicit_null
    let pending = choice_confirmation(AgentOperationKind::UpdateSettings, AgentOperationDelivery::WriteConfirmed);
    assert(pending.0 is Settings && !pending.1);
    let applied = choice_confirmation(AgentOperationKind::RefreshContext, AgentOperationDelivery::ExecutionObserved);
    assert(applied.0 is Context && applied.1);
}

}
