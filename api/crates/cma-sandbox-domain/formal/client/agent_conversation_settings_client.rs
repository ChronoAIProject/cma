use cma_sandbox_domain::agent_preference_record::{same_agent_preferences, AgentPreferences};
use cma_sandbox_domain::agent_setting_record::{same_agent_settings, AgentSettings};
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use vstd::prelude::*;

verus! {

pub fn check_retained_agent_settings_rule(left: &AgentSettings, right: &AgentSettings) {
    let equal = same_agent_settings(left, right);
    assert(equal ==> left.permission_mode == right.permission_mode); // checks retained_agent_settings_rule with agent_conversation_settings_client::check_retained_agent_settings_rule in agent_conversation_settings::settings_keep_exact_prompt_presence_and_permissions
    assert(equal ==> left.model@ == right.model@ && left.reasoning_effort == right.reasoning_effort);
    assert(equal ==> left.system_prompt.is_some() == right.system_prompt.is_some());
    let retained = AgentSettings {
        model: "model".to_owned(), reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded, system_prompt: None,
    };
    let with_prompt = AgentSettings {
        model: "model".to_owned(), reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded, system_prompt: Some("".to_owned()),
    };
    let replay = same_agent_settings(&retained, &retained);
    let changed = same_agent_settings(&retained, &with_prompt);
    assert(replay && !changed);
}

pub fn check_retained_agent_preferences_rule(left: &AgentPreferences, right: &AgentPreferences) {
    let equal = same_agent_preferences(left, right);
    assert(equal ==> left.revision == right.revision); // checks retained_agent_preferences_rule with agent_conversation_settings_client::check_retained_agent_preferences_rule in agent_conversation_settings::preferences_keep_nested_title_and_revision
    assert(equal ==> left.title.is_some() == right.title.is_some());
    let absent = AgentPreferences { title: None, revision: 7 };
    let present = AgentPreferences { title: Some("title".to_owned()), revision: 7 };
    let replay = same_agent_preferences(&absent, &absent);
    let changed = same_agent_preferences(&absent, &present);
    assert(replay && !changed);
}

}
