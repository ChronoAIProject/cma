use super::{retained_skill::valid_retained_skill_material, ResolvedAgentSkill};
use crate::agent_skill_records::{
    history::valid_skill_history, AgentSkillInstallation, MAX_SKILLS,
};
use crate::profiles::SkillRef;
use crate::turn_timeout::approval_checks::identifier;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_resolution_spec.rs");

/// An optional retained conversation ID carries its original untrimmed spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures warm_conversation_id_rule(id, valid)))]
pub fn valid_warm_conversation_id(id: Option<&str>) -> bool {
    let Some(id) = id else {
        return true;
    };
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && identifier(id, 512)
}

/// Once material has been resolved, every archive corresponds to its profile slot.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures resolved_skill_pairs_rule(
    references@, material, valid
)))]
pub fn valid_resolved_skill_pairs(
    references: &[SkillRef],
    material: Option<&[ResolvedAgentSkill]>,
) -> bool {
    let Some(archives) = material else {
        return true;
    };
    if archives.len() > MAX_SKILLS || archives.len() != references.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= archives.len() <= MAX_SKILLS,
            archives.len() == references.len(), material == Some(archives),
            forall|i: int| 0 <= i < index ==>
                #[trigger] resolved_skill_pair(references@[i], archives@[i]),
        decreases archives.len() - index,
    ))]
    while index < archives.len() {
        let reference = &references[index];
        let archive = &archives[index];
        if reference.source as u8 != archive.source as u8
            || reference.id.as_str() != archive.id.as_str()
            || !valid_retained_skill_material(archive)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!resolved_skill_pair(references@[index as int], archives@[index as int]));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(resolved_skill_pair(references@[index as int], archives@[index as int]));
        }
        index += 1;
    }
    true
}

/// Name the first invalid retained field in the original validation order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_resolution_rule(
    warm_id, references@, history@, material, next_fence, max_retries, result
)))]
pub fn validate_skill_resolution(
    warm_id: Option<&str>,
    references: &[SkillRef],
    history: &[AgentSkillInstallation],
    material: Option<&[ResolvedAgentSkill]>,
    next_fence: u64,
    max_retries: u32,
) -> Result<(), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("agent.work.warm_conversation_id");
        reveal_strlit("agent.work.live_skills");
        reveal_strlit("agent.work.resolved_skills");
    }
    if !valid_warm_conversation_id(warm_id) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.work.warm_conversation_id",
        });
    }
    if !valid_skill_history(references, history, material, next_fence, max_retries) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.work.live_skills",
        });
    }
    if !valid_resolved_skill_pairs(references, material) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.work.resolved_skills",
        });
    }
    Ok(())
}
