use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::agent_work::skill_resolution::{
    valid_resolved_skill_pairs, valid_warm_conversation_id, validate_skill_resolution,
};
use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
use cma_sandbox_domain::profiles::SkillRef;
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_warm_conversation_id() {
    let absent = valid_warm_conversation_id(None);
    let trailing_space = valid_warm_conversation_id(Some("a "));
    proof {
        reveal_strlit("a ");
        assert("a "@.last().is_whitespace());
    }
    assert(absent && !trailing_space); // checks warm_conversation_id_rule with skill_resolution_client::check_warm_conversation_id in retained_skill::resolution_preserves_warm_history_and_archive_refusal_order
}

pub fn check_resolved_skill_pairs(references: &[SkillRef], archives: &[ResolvedAgentSkill])
    requires references@.len() == 0, archives@.len() == 1,
{
    let absent = valid_resolved_skill_pairs(references, None);
    let extra = valid_resolved_skill_pairs(references, Some(archives));
    assert(absent && !extra); // checks resolved_skill_pairs_rule with skill_resolution_client::check_resolved_skill_pairs in retained_skill::resolution_preserves_warm_history_and_archive_refusal_order
}

pub fn check_skill_resolution(history: &[AgentSkillInstallation])
    requires history@.len() == 129,
{
    let result = validate_skill_resolution(Some(""), &[], history, None, 4, 5);
    proof {
        reveal_strlit("");
        reveal_strlit("agent.work.warm_conversation_id");
        reveal_strlit("agent.work.live_skills");
        reveal_strlit("agent.work.resolved_skills");
    }
    assert(match result { Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.work.warm_conversation_id"@, _ => false }); // checks skill_resolution_rule with skill_resolution_client::check_skill_resolution in retained_skill::resolution_preserves_warm_history_and_archive_refusal_order
}

}
