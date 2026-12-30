use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::ResolvedAgentSkill;
use layer3_adapter::AgentSkill;

use super::WorkerFailure;
use crate::agent_skills::validate_skill_selection;
use crate::skill_rules;

// formal: core — Pass the caller's material and reference lists unchanged and convert the existing refusal | skill_rules::skill_pin
pub fn validate_skills(
    references: &[SkillRef],
    resolved: &[ResolvedAgentSkill],
) -> Result<(), WorkerFailure> {
    validate_skill_selection(references, resolved).map_err(super::skill_failure)
}

// formal: core — Pair legacy material and runtime skills in order and project locator parser output | skill_rules::runtime_skill
pub fn validate_runtime_skills(
    material: &[ResolvedAgentSkill],
    skills: &[AgentSkill],
) -> Result<(), WorkerFailure> {
    if !skill_rules::skill_count(material.len(), skills.len()) {
        return Err(runtime_skill_changed());
    }
    for (selected, skill) in material.iter().zip(skills) {
        if !skill_rules::runtime_skill(
            &skill.id,
            selected.id.as_str(),
            skill.version.as_deref(),
            &selected.version,
            &skill.archive_sha256,
            &selected.archive_sha256,
        ) || !valid_runtime_skill_locator(&skill.source_url)
        {
            return Err(runtime_skill_changed());
        }
    }
    Ok(())
}

// formal: blocked — Construct the fixed legacy failure with its formatted detail | skill::runtime_skill_rule
fn runtime_skill_changed() -> WorkerFailure {
    WorkerFailure::terminal(
        "agent_skill_invalid",
        "runtime skill locators changed immutable material",
    )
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
