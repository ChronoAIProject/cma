use crate::profiles::agent::retained_optional_text;

verus! {

pub open spec fn retained_agent_settings_rule(left: &AgentSettings, right: &AgentSettings, equal: bool) -> bool {
    equal == ((left.model@, left.reasoning_effort, left.permission_mode, retained_optional_text(&left.system_prompt))
        == (right.model@, right.reasoning_effort, right.permission_mode, retained_optional_text(&right.system_prompt)))
}

}
