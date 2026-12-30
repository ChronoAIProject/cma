verus! {

pub open spec fn retained_optional_text(value: &Option<String>) -> Option<Seq<char>> {
    match value {
        None => None,
        Some(text) => Some(text@),
    }
}

pub open spec fn skill_identity(value: &SkillRef) -> (SkillSource, Seq<char>, Option<Seq<char>>) {
    (value.source, value.id.0@, retained_optional_text(&value.version))
}

pub open spec fn skill_reference_equality_rule(left: &SkillRef, right: &SkillRef, equal: bool) -> bool {
    equal == (skill_identity(left) == skill_identity(right))
}

pub open spec fn agent_profile_settings(value: &AgentProfileContent)
    -> (bool, Option<Seq<char>>, ThinkingEffort, PermissionLevel, Seq<char>)
{
    (value.isolated_agent, retained_optional_text(&value.model), value.thinking_effort,
        value.permission_level, value.system_prompt@)
}

pub open spec fn agent_profile_equality_rule(
    left: &AgentProfileContent, right: &AgentProfileContent, equal: bool,
) -> bool {
    equal == (agent_profile_settings(left) == agent_profile_settings(right)
        && left.skills@.len() == right.skills@.len()
        && forall|slot: int| 0 <= slot < left.skills@.len()
            ==> #[trigger] skill_identity(&left.skills@[slot]) == skill_identity(&right.skills@[slot]))
}

pub open spec fn agent_profile_snapshot_equality_rule(
    left: &AgentProfileSnapshot, right: &AgentProfileSnapshot, equal: bool,
) -> bool {
    equal == ((left.id.0@, left.revision, left.digest@) == (right.id.0@, right.revision, right.digest@)
        && agent_profile_equality_rule(&left.content, &right.content, true))
}

}
