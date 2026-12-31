use crate::agent_skill_records::capacity::catalogue_skill_keys;
use crate::agent_skill_records::material::{effective_skill_material_rule, skill_operation_key_rule};
use crate::agent_skill_records::reference::{live_skill_id_rule, live_skill_version_rule};
use crate::agent_work::resolved_agent_skill_equality_rule;
use crate::agent_work::retained_skill::retained_skill_material_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn retained_skill_origin_rule(
    origin: Option<AgentSkillAdmissionOrigin>, index: usize, fence: u64, valid: bool,
) -> bool {
    valid == match origin {
        None => true,
        Some(origin) => skill_operation_key_rule(index, origin.operation_id)
            && 1 <= origin.originating_fence <= fence,
    }
}

pub open spec fn retained_skill_retry_rule(
    retries: u32, previous: bool, limit: u32, valid: bool,
) -> bool {
    valid == (retries < limit && (previous || retries == 0))
}

pub open spec fn retained_skill_status_rule(
    status: AgentSkillInstallStatus, index: usize, len: usize, material: bool,
    error: Option<&str>, valid: bool,
) -> bool {
    valid == match status {
        AgentSkillInstallStatus::Pending => index as int + 1 == len && error is None,
        AgentSkillInstallStatus::Installed => material && error is None,
        AgentSkillInstallStatus::Failed => error is Some && 0 < error->Some_0.spec_bytes().len() <= 256,
    }
}


pub open spec fn fresh_catalogue_skill_rule(
    profile: Seq<SkillRef>, earlier: Seq<AgentSkillInstallation>, id: Seq<char>, valid: bool,
) -> bool {
    valid == ((forall|i: int| 0 <= i < profile.len() ==> (#[trigger] profile[i]).id.0@ != id)
        && (forall|i: int| 0 <= i < earlier.len() ==> (#[trigger] earlier[i]).reference.id.0@ != id))
}

pub open spec fn reference_version_text(reference: SkillRef) -> Option<Seq<char>> {
    match reference.version {
        None => None,
        Some(version) => Some(version@),
    }
}

pub open spec fn retained_replacement_rule(
    profile: Seq<SkillRef>, earlier: Seq<AgentSkillInstallation>,
    prepared: Option<&[ResolvedAgentSkill]>, reference: SkillRef,
    previous: Option<ResolvedAgentSkill>, valid: bool,
) -> bool {
    match previous {
        None => fresh_catalogue_skill_rule(profile, earlier, reference.id.0@, valid),
        Some(expected) => exists|actual: Option<&ResolvedAgentSkill>|
            #[trigger] effective_skill_material_rule(earlier, prepared, reference.id.0@, actual)
            && (valid == (actual is Some
                && resolved_agent_skill_equality_rule(actual->Some_0, &expected, true)
                && retained_skill_material_rule(&expected, true)
                && reference.source == expected.source
                && reference_version_text(reference) != Some(expected.version@))),
    }
}

pub open spec fn installed_skill_material_rule(
    reference: SkillRef, material: Option<ResolvedAgentSkill>, valid: bool,
) -> bool {
    valid == match material {
        None => true,
        Some(archive) => retained_skill_material_rule(&archive, true)
            && archive.id.0@ == reference.id.0@ && archive.source == reference.source
            && reference_version_text(reference) == Some(archive.version@),
    }
}

pub open spec fn history_field_text(value: Option<String>, text: Option<&str>) -> bool {
    match (value, text) {
        (None, None) => true,
        (Some(original), Some(borrowed)) => original@ == borrowed@,
        _ => false,
    }
}

pub open spec fn retained_skill_history_row(
    profile: Seq<SkillRef>, history: Seq<AgentSkillInstallation>, prepared: Option<&[ResolvedAgentSkill]>,
    fence: u64, max_retries: u32, index: int,
) -> bool {
    let row = history[index];
    &&& 0 <= index < history.len()
    &&& (exists|id: &str, version: Option<&str>|
        id@ == row.reference.id.0@ && history_field_text(row.reference.version, version)
        && #[trigger] live_skill_id_rule(id, true) && #[trigger] live_skill_version_rule(version, true))
    &&& retained_skill_origin_rule(row.origin, index as usize, fence, true)
    &&& retained_skill_retry_rule(row.preparation_retries, row.previous is Some, max_retries, true)
    &&& retained_replacement_rule(profile, history.take(index), prepared, row.reference, row.previous, true)
    &&& installed_skill_material_rule(row.reference, row.material, true)
    &&& (exists|error: Option<&str>| history_field_text(row.error, error)
        && #[trigger] retained_skill_status_rule(
            row.status, index as usize, history.len() as usize, row.material is Some, error, true))
}

pub open spec fn retained_skill_history_rule(
    profile: Seq<SkillRef>, history: Seq<AgentSkillInstallation>, prepared: Option<&[ResolvedAgentSkill]>,
    fence: u64, max_retries: u32, valid: bool,
) -> bool {
    valid == (catalogue_skill_keys(profile, history).len() <= MAX_SKILLS && history.len() <= MAX_ATTEMPTS
        && forall|i: int| 0 <= i < history.len()
            ==> #[trigger] retained_skill_history_row(profile, history, prepared, fence, max_retries, i))
}

}
