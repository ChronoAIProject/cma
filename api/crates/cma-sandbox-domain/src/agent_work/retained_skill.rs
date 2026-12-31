use super::ResolvedAgentSkill;
use crate::binding::validation::valid_sha256;
use crate::turn_timeout::approval_checks::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_skill_spec.rs");

/// Check an optional label or required version using the retained archive text rules.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_skill_text_rule(text, valid)))]
pub fn valid_retained_skill_text(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && identifier(text, 256)
}

/// Check the retained catalogue identifier, label, version and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_skill_material_rule(skill, valid)))]
pub fn valid_retained_skill_material(skill: &ResolvedAgentSkill) -> bool {
    let id = skill.id.as_str().as_bytes();
    !id.is_empty()
        && id.len() <= 256
        && match &skill.name {
            None => true,
            Some(name) => valid_retained_skill_text(name.as_str()),
        }
        && valid_retained_skill_text(skill.version.as_str())
        && valid_sha256(skill.archive_sha256.as_str())
}
