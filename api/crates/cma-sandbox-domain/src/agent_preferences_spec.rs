use crate::agent_preference_record::valid_title_rule;

verus! {

pub open spec fn agent_preferences_are_default(preferences: AgentPreferencesView<'_>) -> bool {
    preferences.title is None && preferences.revision == 0
}

pub open spec fn agent_preferences_empty_result(
    preferences: AgentPreferencesView<'_>, empty: bool,
) -> bool {
    empty <==> agent_preferences_are_default(preferences)
}

pub open spec fn agent_preferences_validation_result(
    preferences: AgentPreferencesView<'_>, valid: bool,
) -> bool {
    &&& preferences.title is None ==> valid
    &&& preferences.title is Some ==> valid_title_rule(preferences.title->0@, valid)
}

pub open spec fn expected_initial_agent_preferences<'a>(
    name: Option<&'a str>,
    cleaned: Option<&'a str>,
    origin: AgentPreferenceOrigin,
    revision: u64,
) -> Option<InitialAgentPreferences<'a>> {
    if let Some(name) = name {
        if let Some(title) = cleaned {
            let valid = exists |accepted: bool|
                #[trigger] valid_title_rule(name@, accepted) && accepted;
            if valid && name@.len() > 0 && title@.len() > 0 && revision == 0
                && (origin is Manual || origin is Lifecycle || name@ == title@)
            {
                Some(InitialAgentPreferences {
                    stored_title: Some(title),
                    preferences: AgentPreferencesView {
                        title: if name@ == title@ { None } else { Some(name) },
                        revision,
                    },
                })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        Some(InitialAgentPreferences {
            stored_title: None,
            preferences: AgentPreferencesView { title: None, revision: 0 },
        })
    }
}

pub open spec fn agent_preferences_creation_result<'a>(
    name: Option<&'a str>,
    cleaned: Option<&'a str>,
    origin: AgentPreferenceOrigin,
    revision: u64,
    result: Option<InitialAgentPreferences<'a>>,
) -> bool {
    result == expected_initial_agent_preferences(name, cleaned, origin, revision)
}

pub open spec fn same_title_text(left: Option<&str>, right: Option<&str>) -> bool {
    (left is None && right is None)
        || (left matches Some(l) && right matches Some(r) && l@ == r@)
}

pub open spec fn agent_preferences_admission_result(
    preferences: AgentPreferencesView<'_>,
    stored: Option<&str>,
    cleaned: Option<&str>,
    origin: AgentPreferenceOrigin,
    valid: bool,
) -> bool {
    let created = expected_initial_agent_preferences(
        preferences.title, cleaned, origin, preferences.revision,
    );
    valid <==> agent_preferences_are_default(preferences) || (
        created matches Some(created)
        && same_title_text(created.stored_title, stored)
        && same_title_text(created.preferences.title, preferences.title)
        && created.preferences.revision == preferences.revision
    )
}

}
