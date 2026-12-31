use super::{AgentSkillInstallStatus, AgentSkillInstallation};
use crate::agent_work::ResolvedAgentSkill;
use cma_types::SkillId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("material_spec.rs");

/// Find the newest installation for this catalogue skill that reached Installed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures latest_installed_skill_rule(
    installations@, id.0@, result
)))]
pub fn latest_installed_skill(
    installations: &[AgentSkillInstallation],
    id: &SkillId,
) -> Option<usize> {
    let mut end = installations.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= installations.len(),
            forall|i: int| end <= i < installations.len()
                ==> !installed_skill_matches(#[trigger] installations@[i], id.0@),
        decreases end,
    ))]
    while end > 0 {
        end -= 1;
        let item = &installations[end];
        if item.reference.id.as_str() == id.as_str()
            && matches!(item.status, AgentSkillInstallStatus::Installed)
        {
            return Some(end);
        }
    }
    None
}

/// Find the first material for this catalogue skill in the original profile resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_prepared_skill_rule(
    resolved, id.0@, result
)))]
pub fn first_prepared_skill<'a>(
    resolved: Option<&'a [ResolvedAgentSkill]>,
    id: &SkillId,
) -> Option<&'a ResolvedAgentSkill> {
    let Some(prepared) = resolved else {
        return None;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prepared.len(), resolved == Some(prepared),
            forall|i: int| 0 <= i < index
                ==> (#[trigger] prepared@[i]).id.0@ != id.0@,
        decreases prepared.len() - index,
    ))]
    while index < prepared.len() {
        let skill = &prepared[index];
        if skill.id.as_str() == id.as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(prepared@[index as int] == *skill);
                assert(first_prepared_skill_rule(resolved, id.0@, Some(skill)));
            }
            return Some(skill);
        }
        index += 1;
    }
    None
}

/// Use the latest installed row's material, falling back to profile material if it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effective_skill_material_rule(
    installations@, prepared, id.0@, result
)))]
pub fn effective_skill_material<'a>(
    installations: &'a [AgentSkillInstallation],
    prepared: Option<&'a [ResolvedAgentSkill]>,
    id: &SkillId,
) -> Option<&'a ResolvedAgentSkill> {
    if let Some(index) = latest_installed_skill(installations, id) {
        if let Some(material) = installations[index].material.as_ref() {
            return Some(material);
        }
    }
    first_prepared_skill(prepared, id)
}

/// Render the retained operation key using the canonical decimal renderer.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires index < usize::MAX,
    ensures skill_operation_key_rule(index, result),
))]
pub fn skill_operation_id(index: usize) -> String {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("install-skill:"); }
    crate::sandbox::service_admission::append_allocation_decimal("install-skill:".to_owned(), (index + 1) as u64)
}

/// Build pending work from the current immutable skill history and the next ordinary fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_skill_installation_rule(
    installations@, prepared, reference, fence, result
)))]
pub fn pending_skill_installation(
    installations: &[AgentSkillInstallation],
    prepared: Option<&[ResolvedAgentSkill]>,
    reference: crate::profiles::SkillRef,
    fence: u64,
) -> Option<AgentSkillInstallation> {
    let previous = effective_skill_material(installations, prepared, &reference.id);
    let material = match previous {
        None => None,
        Some(skill) => Some(ResolvedAgentSkill {
            source: skill.source,
            id: SkillId(skill.id.as_str().to_owned()),
            name: match &skill.name {
                Some(name) => Some(name.as_str().to_owned()),
                None => None,
            },
            version: skill.version.as_str().to_owned(),
            archive_sha256: skill.archive_sha256.as_str().to_owned(),
        }),
    };
    if installations.len() == usize::MAX {
        return None;
    }
    Some(AgentSkillInstallation {
        reference,
        origin: Some(super::AgentSkillAdmissionOrigin {
            operation_id: skill_operation_id(installations.len()),
            originating_fence: fence,
        }),
        preparation_retries: 0,
        previous: material,
        status: AgentSkillInstallStatus::Pending,
        material: None,
        error: None,
    })
}
