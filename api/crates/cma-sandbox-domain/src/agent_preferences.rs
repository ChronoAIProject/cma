//! Validate stored Agent preferences and the exact values allowed at creation.

use crate::agent_creation_title::creation_title;
use crate::agent_preference_record::valid_title;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_preferences_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AgentPreferenceOrigin {
    Manual,
    Lifecycle,
    WorkspaceProfile,
    Trigger,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentPreferencesView<'a> {
    pub title: Option<&'a str>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialAgentPreferences<'a> {
    pub stored_title: Option<&'a str>,
    pub preferences: AgentPreferencesView<'a>,
}

// Rule — Default preferences have no title and revision zero.
#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures agent_preferences_empty_result(preferences, empty)))]
pub fn agent_preferences_are_empty(preferences: AgentPreferencesView<'_>) -> bool {
    preferences.title.is_none() && preferences.revision == 0
}

// Rule — A stored preference may omit its title. A present title must satisfy the existing Agent title grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_preferences_validation_result(preferences, valid)))]
pub fn valid_agent_preferences(preferences: AgentPreferencesView<'_>) -> bool {
    match preferences.title {
        None => true,
        Some(title) => valid_title(title),
    }
}

// Rule — An absent name yields default preferences. A present name uses the exact title pair allowed by the existing creation rule.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures agent_preferences_creation_result(name, cleaned, origin, revision, result),
))]
pub fn agent_preferences_for_creation<'a>(
    name: Option<&'a str>,
    cleaned: Option<&'a str>,
    origin: AgentPreferenceOrigin,
    revision: u64,
) -> Option<InitialAgentPreferences<'a>> {
    let Some(name) = name else {
        return Some(InitialAgentPreferences {
            stored_title: None,
            preferences: AgentPreferencesView {
                title: None,
                revision: 0,
            },
        });
    };

    let owner_named = matches!(
        origin,
        AgentPreferenceOrigin::Manual | AgentPreferenceOrigin::Lifecycle
    );
    let Some((title, exact)) =
        creation_title(name, cleaned, valid_title(name), owner_named, revision)
    else {
        return None;
    };
    Some(InitialAgentPreferences {
        stored_title: Some(title),
        preferences: AgentPreferencesView {
            title: exact,
            revision,
        },
    })
}

// Rule — Admission accepts default preferences or the exact stored title and preferences reproduced by creation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures agent_preferences_admission_result(preferences, stored, cleaned, origin, valid),
))]
pub fn agent_preferences_valid_at_admission(
    preferences: AgentPreferencesView<'_>,
    stored: Option<&str>,
    cleaned: Option<&str>,
    origin: AgentPreferenceOrigin,
) -> bool {
    if agent_preferences_are_empty(preferences) {
        return true;
    }
    let Some(created) =
        agent_preferences_for_creation(preferences.title, cleaned, origin, preferences.revision)
    else {
        return false;
    };
    same_title(created.stored_title, stored)
        && same_title(created.preferences.title, preferences.title)
        && created.preferences.revision == preferences.revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures equal == same_title_text(left, right)))]
fn same_title(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}
