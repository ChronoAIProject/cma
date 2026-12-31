use super::{
    AgentSkillAdmissionOrigin, AgentSkillInstallStatus, AgentSkillInstallation, MAX_ATTEMPTS,
    MAX_SKILLS,
};
use crate::agent_work::{retained_skill::valid_retained_skill_material, ResolvedAgentSkill};
use crate::profiles::SkillRef;
use cma_types::SkillId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("history_spec.rs");

/// A present installation origin must match its position and the original fence bound.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires index < usize::MAX,
    ensures retained_skill_origin_rule(
        match origin { Some(origin) => Some(*origin), None => None }, index, fence, valid
    )
))]
pub fn valid_skill_origin(
    origin: Option<&AgentSkillAdmissionOrigin>,
    index: usize,
    fence: u64,
) -> bool {
    match origin {
        None => true,
        Some(origin) => {
            origin.operation_id.as_str() == super::material::skill_operation_id(index).as_str()
                && 0 < origin.originating_fence
                && origin.originating_fence <= fence
        }
    }
}

/// Retries must fit the runtime allowance and apply only to a replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_skill_retry_rule(
    retries, previous is Some, limit, valid
)))]
pub fn valid_skill_retry(retries: u32, previous: Option<&ResolvedAgentSkill>, limit: u32) -> bool {
    retries < limit && (previous.is_some() || retries == 0)
}

/// Require last position for pending, material for installed, and a bounded failure text for failed.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_skill_status_rule(
    status, index, len, material is Some, error, valid
)))]
pub fn valid_skill_status(
    status: AgentSkillInstallStatus,
    index: usize,
    len: usize,
    material: Option<&ResolvedAgentSkill>,
    error: Option<&str>,
) -> bool {
    match status {
        AgentSkillInstallStatus::Pending => index.checked_add(1) == Some(len) && error.is_none(),
        AgentSkillInstallStatus::Installed => material.is_some() && error.is_none(),
        AgentSkillInstallStatus::Failed => match error {
            Some(error) => !error.is_empty() && error.as_bytes().len() <= 256,
            None => false,
        },
    }
}

/// Decide whether an installation without a previous archive is introducing a new ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures fresh_catalogue_skill_rule(
    profile@, earlier@, id.0@, valid
)))]
pub fn fresh_catalogue_skill(
    profile: &[SkillRef],
    earlier: &[AgentSkillInstallation],
    id: &SkillId,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= profile.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] profile@[i]).id.0@ != id.0@,
        decreases profile.len() - index,
    ))]
    while index < profile.len() {
        if profile[index].id.as_str() == id.as_str() {
            return false;
        }
        index += 1;
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= earlier.len(),
            forall|i: int| 0 <= i < profile.len() ==> (#[trigger] profile@[i]).id.0@ != id.0@,
            forall|i: int| 0 <= i < index ==> (#[trigger] earlier@[i]).reference.id.0@ != id.0@,
        decreases earlier.len() - index,
    ))]
    while index < earlier.len() {
        if earlier[index].reference.id.as_str() == id.as_str() {
            return false;
        }
        index += 1;
    }
    true
}

/// A replacement must identify the exact effective archive and request a different version.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_replacement_rule(
    profile@, earlier@, prepared, *reference,
    match previous { Some(previous) => Some(*previous), None => None }, valid
)))]
pub fn valid_skill_replacement(
    profile: &[SkillRef],
    earlier: &[AgentSkillInstallation],
    prepared: Option<&[ResolvedAgentSkill]>,
    reference: &SkillRef,
    previous: Option<&ResolvedAgentSkill>,
) -> bool {
    match previous {
        None => fresh_catalogue_skill(profile, earlier, &reference.id),
        Some(expected) => {
            let Some(actual) =
                super::material::effective_skill_material(earlier, prepared, &reference.id)
            else {
                return false;
            };
            crate::agent_work::same_resolved_agent_skill(actual, expected)
                && valid_retained_skill_material(expected)
                && reference.source as u8 == expected.source as u8
                && match &reference.version {
                    None => true,
                    Some(version) => version.as_str() != expected.version.as_str(),
                }
        }
    }
}

/// An optional installation archive must be a valid archive for this exact reference.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures installed_skill_material_rule(
    *reference, match material { Some(material) => Some(*material), None => None }, valid
)))]
pub fn valid_installed_skill_material(
    reference: &SkillRef,
    material: Option<&ResolvedAgentSkill>,
) -> bool {
    match material {
        None => true,
        Some(material) => {
            valid_retained_skill_material(material)
                && material.id.as_str() == reference.id.as_str()
                && material.source as u8 == reference.source as u8
                && match &reference.version {
                    None => false,
                    Some(version) => version.as_str() == material.version.as_str(),
                }
        }
    }
}

/// Validate the original retained installation history and profile capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_skill_history_rule(
    profile@, history@, prepared, fence, max_retries, valid
)))]
pub fn valid_skill_history(
    profile: &[SkillRef],
    history: &[AgentSkillInstallation],
    prepared: Option<&[ResolvedAgentSkill]>,
    fence: u64,
    max_retries: u32,
) -> bool {
    if super::capacity::catalogue_skill_count(profile, history) > MAX_SKILLS
        || history.len() > MAX_ATTEMPTS
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= history.len() <= MAX_ATTEMPTS,
            catalogue_skill_keys(profile@, history@).len() <= MAX_SKILLS,
            forall|i: int| 0 <= i < index ==> #[trigger] retained_skill_history_row(profile@, history@, prepared, fence, max_retries, i),
        decreases history.len() - index,
    ))]
    while index < history.len() {
        let item = &history[index];
        let earlier = &history[..index];
        let id = item.reference.id.as_str();
        let version = match &item.reference.version {
            None => None,
            Some(version) => Some(version.as_str()),
        };
        let error = match &item.error {
            None => None,
            Some(error) => Some(error.as_str()),
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(*item == history@[index as int]);
            assert(earlier@ =~= history@.take(index as int));
            assert(id@ == item.reference.id.0@);
            assert(history_field_text(item.reference.version, version));
            assert(history_field_text(item.error, error));
            assert forall|candidate: Option<&str>|
                #[trigger] history_field_text(item.reference.version, candidate) implies
                    live_skill_version_rule(candidate, true) == live_skill_version_rule(version, true) by {
                match (candidate, version) {
                    (Some(candidate), Some(version)) => { assert(candidate@ == version@); }
                    _ => {}
                }
            }
            assert forall|candidate: Option<&str>|
                #[trigger] history_field_text(item.error, candidate) implies
                    retained_skill_status_rule(item.status, index, history.len(), item.material is Some, candidate, true)
                        == retained_skill_status_rule(item.status, index, history.len(), item.material is Some, error, true) by {
                match (candidate, error) {
                    (Some(candidate), Some(error)) => { assert(candidate@ == error@); }
                    _ => {}
                }
            }
        }
        if !super::reference::valid_live_skill_reference(id, version)
            || !valid_skill_origin(item.origin.as_ref(), index, fence)
            || !valid_skill_retry(
                item.preparation_retries,
                item.previous.as_ref(),
                max_retries,
            )
            || !valid_skill_replacement(
                profile,
                earlier,
                prepared,
                &item.reference,
                item.previous.as_ref(),
            )
            || !valid_installed_skill_material(&item.reference, item.material.as_ref())
            || !valid_skill_status(
                item.status,
                index,
                history.len(),
                item.material.as_ref(),
                error,
            )
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!retained_skill_history_row(profile@, history@, prepared, fence, max_retries, index as int));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(0 <= index as int && (index as int) < history@.len());
            assert((index as int) as usize == index);
            assert(history@.len() as usize == history.len());
            assert(live_skill_id_rule(id, true));
            assert(live_skill_version_rule(version, true));
            assert(exists|observed_id: &str, observed_version: Option<&str>|
                observed_id@ == item.reference.id.0@
                && history_field_text(item.reference.version, observed_version)
                && #[trigger] live_skill_id_rule(observed_id, true)
                && #[trigger] live_skill_version_rule(observed_version, true));
            assert(retained_skill_origin_rule(item.origin, index, fence, true));
            assert(retained_skill_retry_rule(item.preparation_retries, item.previous is Some, max_retries, true));
            assert(retained_replacement_rule(profile@, history@.take(index as int), prepared, item.reference, item.previous, true));
            assert(installed_skill_material_rule(item.reference, item.material, true));
            assert(retained_skill_status_rule(item.status, index, history.len(), item.material is Some, error, true));
            assert(exists|observed_error: Option<&str>| history_field_text(item.error, observed_error)
                && #[trigger] retained_skill_status_rule(item.status, index, history.len(), item.material is Some, observed_error, true));
            assert(retained_skill_history_row(profile@, history@, prepared, fence, max_retries, index as int));
        }
        index += 1;
    }
    true
}
