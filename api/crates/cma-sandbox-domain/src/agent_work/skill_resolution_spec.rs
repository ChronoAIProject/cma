use crate::agent_skill_records::history::retained_skill_history_rule;
use crate::agent_work::retained_skill::retained_skill_material_rule;
use crate::turn_timeout::approval_checks::timeout_identifier_scalar;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn warm_conversation_id_rule(id: Option<&str>, valid: bool) -> bool {
    valid == match id {
        None => true,
        Some(id) => {
            &&& 0 < id@.len()
            &&& encode_utf8(id@).len() <= 512
            &&& !id@[0].is_whitespace()
            &&& !id@.last().is_whitespace()
            &&& forall|i: int| 0 <= i < id@.len() ==> timeout_identifier_scalar(#[trigger] id@[i])
        },
    }
}

pub open spec fn resolved_skill_pair(reference: SkillRef, archive: ResolvedAgentSkill) -> bool {
    reference.source == archive.source && reference.id.0@ == archive.id.0@
        && retained_skill_material_rule(&archive, true)
}

pub open spec fn resolved_skill_pairs_rule(
    references: Seq<SkillRef>, material: Option<&[ResolvedAgentSkill]>, valid: bool,
) -> bool {
    valid == match material {
        None => true,
        Some(archives) => archives@.len() == references.len()
            && archives@.len() <= MAX_SKILLS
            && forall|i: int| 0 <= i < archives@.len()
                ==> #[trigger] resolved_skill_pair(references[i], archives@[i]),
    }
}

pub open spec fn skill_resolution_rule(
    warm_id: Option<&str>, references: Seq<SkillRef>, history: Seq<AgentSkillInstallation>,
    material: Option<&[ResolvedAgentSkill]>, next_fence: u64, max_retries: u32,
    result: Result<(), SandboxModelError>,
) -> bool {
    let warm_valid = warm_conversation_id_rule(warm_id, true);
    let history_valid = retained_skill_history_rule(references, history, material, next_fence, max_retries, true);
    let pairs_valid = resolved_skill_pairs_rule(references, material, true);
    match result {
        Ok(()) => warm_valid && history_valid && pairs_valid,
        Err(SandboxModelError::InvalidValue { field }) =>
            (field@ == "agent.work.warm_conversation_id"@ && !warm_valid)
            || (field@ == "agent.work.live_skills"@ && warm_valid && !history_valid)
            || (field@ == "agent.work.resolved_skills"@ && warm_valid && history_valid && !pairs_valid),
        _ => false,
    }
}

}
