use cma_sandbox_domain::agent_skill_records::material::{
    effective_skill_material, first_prepared_skill, latest_installed_skill,
};
use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
use cma_types::SkillId;
use vstd::prelude::*;

verus! {

pub fn check_latest_installed_skill(rows: &[AgentSkillInstallation], id: &SkillId)
    requires
        rows@.len() == 2,
        rows@[0].reference.id.0@ == id.0@, rows@[0].status is Installed,
        rows@[1].reference.id.0@ == id.0@, rows@[1].status is Installed,
{
    let selected = latest_installed_skill(rows, id);
    let absent = latest_installed_skill(&[], id);
    assert(selected == Some(1usize) && absent is None); // checks latest_installed_skill_rule with skill_material_client::check_latest_installed_skill in skill_material::effective_material_keeps_latest_install_and_profile_fallback
}

pub fn check_first_prepared_skill(rows: &[ResolvedAgentSkill], id: &SkillId)
    requires rows@.len() == 2, rows@[0].id.0@ == id.0@, rows@[1].id.0@ == id.0@,
{
    let selected = first_prepared_skill(Some(rows), id);
    let absent = first_prepared_skill(None, id);
    assert(selected is Some && *selected->Some_0 == rows@[0] && absent is None); // checks first_prepared_skill_rule with skill_material_client::check_first_prepared_skill in skill_material::effective_material_keeps_latest_install_and_profile_fallback
}

pub fn check_effective_skill_material(rows: &[AgentSkillInstallation], id: &SkillId)
    requires rows@.len() == 1, rows@[0].reference.id.0@ == id.0@, rows@[0].status is Installed,
        rows@[0].material is Some,
{
    let selected = effective_skill_material(rows, None, id);
    let absent = effective_skill_material(&[], None, id);
    assert(selected is Some && *selected->Some_0 == rows@[0].material->Some_0 && absent is None); // checks effective_skill_material_rule with skill_material_client::check_effective_skill_material in skill_material::effective_material_keeps_latest_install_and_profile_fallback
}

}
