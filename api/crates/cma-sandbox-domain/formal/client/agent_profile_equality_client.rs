use cma_sandbox_domain::profiles::agent::{
    same_agent_profile, same_skill_reference, AgentProfileContent, PermissionLevel, SkillRef,
    SkillSource, ThinkingEffort,
};
use cma_sandbox_domain::profiles::agent::skill_identity;
use cma_types::SkillId;
use vstd::prelude::*;

verus! {

pub fn check_skill_reference_equality(left: &SkillRef, right: &SkillRef) {
    let equal = same_skill_reference(left, right);
    assert(equal ==> left.id.0@ == right.id.0@ && match (&left.version, &right.version) { (None, None) => true, (Some(left), Some(right)) => left@ == right@, _ => false }); // checks skill_reference_equality_rule with agent_profile_equality_client::check_skill_reference_equality in binding_agent_profile_equality::retained_skill_versions_preserve_optional_text
    let unpinned = SkillRef { source: SkillSource::Ornn, id: SkillId("skill".to_owned()), version: None };
    let pinned = SkillRef { source: SkillSource::Ornn, id: SkillId("skill".to_owned()), version: Some("v1".to_owned()) };
    let replay = same_skill_reference(&unpinned, &unpinned);
    let changed = same_skill_reference(&unpinned, &pinned);
    assert(replay && !changed);
}

pub fn check_agent_profile_equality(left: &AgentProfileContent, right: &AgentProfileContent) {
    let equal = same_agent_profile(left, right);
    assert(equal ==> left.system_prompt@ == right.system_prompt@); // checks agent_profile_equality_rule with agent_profile_equality_client::check_agent_profile_equality in binding_agent_profile_equality::retained_agent_profiles_preserve_settings_and_skill_order
    assert(equal ==> left.isolated_agent == right.isolated_agent
        && left.permission_level == right.permission_level
        && left.thinking_effort == right.thinking_effort
        && left.skills@.len() == right.skills@.len());
    assert forall|slot: int| equal && 0 <= slot < left.skills@.len()
        implies #[trigger] left.skills@[slot].id.0@ == right.skills@[slot].id.0@ by {
        assert(skill_identity(&left.skills@[slot]) == skill_identity(&right.skills@[slot]));
    }
    let original = AgentProfileContent {
        isolated_agent: false, model: None, thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Guarded, skills: Vec::new(),
        system_prompt: "recorded".to_owned(),
    };
    let changed = AgentProfileContent {
        isolated_agent: false, model: None, thinking_effort: ThinkingEffort::High,
        permission_level: PermissionLevel::Guarded, skills: Vec::new(),
        system_prompt: "changed".to_owned(),
    };
    proof {
        reveal_strlit("recorded");
        reveal_strlit("changed");
    }
    let replay = same_agent_profile(&original, &original);
    let differs = same_agent_profile(&original, &changed);
    assert(replay && !differs);
}

}
