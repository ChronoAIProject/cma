use crate::profiles::agent::retained_optional_text;

verus! {

pub open spec fn resolved_agent_skill_equality_rule(
    left: &ResolvedAgentSkill, right: &ResolvedAgentSkill, equal: bool,
) -> bool {
    let original = (left.source, left.id.0@, left.version@, left.archive_sha256@);
    let observed = (right.source, right.id.0@, right.version@, right.archive_sha256@);
    equal == (original == observed
        && retained_optional_text(&left.name) == retained_optional_text(&right.name))
}

}
