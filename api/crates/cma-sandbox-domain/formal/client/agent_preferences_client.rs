use cma_sandbox_domain::agent_preference_record::valid_title_rule;
use cma_sandbox_domain::agent_preferences::{AgentPreferenceOrigin::*, *};
use vstd::prelude::*;

verus! {

pub fn default_preferences_require_an_absent_title_and_zero_revision(name: &str) {
    let empty = agent_preferences_are_empty(AgentPreferencesView { title: None, revision: 0 });
    let revised = agent_preferences_are_empty(AgentPreferencesView { title: None, revision: 1 });
    let named = agent_preferences_are_empty(AgentPreferencesView { title: Some(name), revision: 0 });
    assert(empty && !revised && !named); // checks agent_preferences_empty_result with default_preferences_require_an_absent_title_and_zero_revision in agent_preferences::default_requires_an_absent_title_and_zero_revision
}

pub fn stored_preferences_validate_only_present_titles(valid: &str, invalid: &str)
    requires valid_title_rule(valid@, true), valid_title_rule(invalid@, false),
{
    let absent = valid_agent_preferences(AgentPreferencesView { title: None, revision: u64::MAX });
    let named = valid_agent_preferences(AgentPreferencesView { title: Some(valid), revision: u64::MAX });
    let refused = valid_agent_preferences(AgentPreferencesView { title: Some(invalid), revision: 0 });
    assert(absent && named && !refused); // checks agent_preferences_validation_result with stored_preferences_validate_only_present_titles in agent_preferences::stored_title_uses_unicode_scalar_count_independent_of_revision
}

pub fn creation_keeps_the_exact_title_pair(name: &str, cooked: &str)
    requires
        valid_title_rule(name@, true),
        name@.len() > 0,
        cooked@.len() > 0,
        name@ != cooked@,
{
    let default = agent_preferences_for_creation(None, None, Trigger, u64::MAX);
    let manual = agent_preferences_for_creation(Some(name), Some(cooked), Manual, 0);
    let lifecycle = agent_preferences_for_creation(Some(name), Some(cooked), Lifecycle, 0);
    let profile = agent_preferences_for_creation(Some(name), Some(cooked), WorkspaceProfile, 0);
    let trigger = agent_preferences_for_creation(Some(name), Some(cooked), Trigger, 0);
    let unchanged = agent_preferences_for_creation(Some(name), Some(name), Trigger, 0);
    let revised = agent_preferences_for_creation(Some(name), Some(name), Manual, 1);
    let uncleanable = agent_preferences_for_creation(Some(name), None, Manual, 0);
    assert(default is Some && default->0.stored_title is None
        && default->0.preferences.title is None && default->0.preferences.revision == 0
        && manual is Some && manual->0.stored_title == Some(cooked)
        && manual->0.preferences.title == Some(name) && manual->0.preferences.revision == 0
        && lifecycle == manual && profile is None && trigger is None
        && unchanged is Some && unchanged->0.stored_title == Some(name)
        && unchanged->0.preferences.title is None && unchanged->0.preferences.revision == 0
        && uncleanable is None);
    assert(revised is None); // checks agent_preferences_creation_result with creation_keeps_the_exact_title_pair in agent_preferences::creation_preserves_both_titles_and_the_original_origin_rules
}

pub fn admission_checks_both_titles_and_the_default(name: &str, cooked: &str)
    requires
        valid_title_rule(name@, true),
        name@.len() > 0,
        cooked@.len() > 0,
        name@ != cooked@,
{
    let empty = AgentPreferencesView { title: None, revision: 0 };
    let revised = AgentPreferencesView { title: None, revision: 1 };
    let exact = AgentPreferencesView { title: Some(name), revision: 0 };
    let default = agent_preferences_valid_at_admission(empty, Some(name), None, Trigger);
    let missing = agent_preferences_valid_at_admission(revised, None, None, Manual);
    let accepted = agent_preferences_valid_at_admission(exact, Some(cooked), Some(cooked), Manual);
    let wrong_stored = agent_preferences_valid_at_admission(exact, Some(name), Some(cooked), Manual);
    let wrong_preferences = agent_preferences_valid_at_admission(exact, Some(name), Some(name), Manual);
    let wrong_origin = agent_preferences_valid_at_admission(exact, Some(cooked), Some(cooked), Trigger);
    assert(default && !missing && accepted && !wrong_stored && !wrong_preferences && !wrong_origin); // checks agent_preferences_admission_result with admission_checks_both_titles_and_the_default in agent_preferences::admission_needs_both_the_cooked_title_and_the_reconstructed_preferences
}

}
