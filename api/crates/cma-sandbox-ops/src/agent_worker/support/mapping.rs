use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::ResolvedAgentSkill;
use layer3_adapter::AgentSkill;

use super::WorkerFailure;
use crate::agent_skills::validate_skill_selection;

// formal: blocked — Legacy material/reference validation and error conversion | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn validate_skills(
    references: &[SkillRef],
    resolved: &[ResolvedAgentSkill],
) -> Result<(), WorkerFailure> {
    validate_skill_selection(references, resolved).map_err(super::skill_failure)
}

// formal: blocked — Legacy material list, ordered identity, pinned version/digest and locator validation | funding_reconciliation::skill_archive_and_locator_values_keep_the_existing_format
pub fn validate_runtime_skills(
    material: &[ResolvedAgentSkill],
    skills: &[AgentSkill],
) -> Result<(), WorkerFailure> {
    if material.len() != skills.len()
        || !material.iter().zip(skills).all(|(selected, skill)| {
            selected.id.as_str() == skill.id
                && Some(selected.version.as_str()) == skill.version.as_deref()
                && selected.archive_sha256 == skill.archive_sha256
                && valid_runtime_skill_locator(&skill.source_url)
        })
    {
        return Err(WorkerFailure::terminal(
            "agent_skill_invalid",
            "runtime skill locators changed immutable material",
        ));
    }
    Ok(())
}

// formal: core — Bound and parse library URL, then project its exact scheme, host, credentials and fragment facts | operation_rules::skill_locator
pub fn valid_runtime_skill_locator(locator: &str) -> bool {
    if locator.len() > 2048 {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(locator) else {
        return false;
    };
    crate::operation_rules::skill_locator(
        locator.len(),
        url.scheme(),
        url.host_str().is_some(),
        url.username().is_empty(),
        url.password().is_none(),
        url.fragment().is_none(),
    )
}
