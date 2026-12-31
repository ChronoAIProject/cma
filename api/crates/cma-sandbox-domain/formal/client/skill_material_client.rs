use cma_sandbox_domain::agent_skill_records::material::{
    effective_skill_material, first_prepared_skill, latest_installed_skill, skill_operation_id,
    pending_skill_installation,
};
use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
use cma_sandbox_domain::profiles::SkillRef;
use cma_sandbox_domain::sandbox::service_admission::allocation_decimal_digits;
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


pub fn check_skill_operation_key() {
    let first = skill_operation_id(0);
    let bound = skill_operation_id(127);
    proof {
        reveal_strlit("install-skill:");
        reveal_strlit("install-skill:1");
        reveal_strlit("install-skill:128");
        reveal_with_fuel(allocation_decimal_digits, 4);
    }
    assert(first@ =~= "install-skill:1"@ && bound@ =~= "install-skill:128"@); // checks skill_operation_key_rule with skill_material_client::check_skill_operation_key in store_cases::skill_admission_carries_the_previous_material_and_next_fence
}

pub fn check_pending_skill_installation(reference: SkillRef) {
    let ghost original = reference;
    let pending = pending_skill_installation(&[], None, reference, 11);
    assert(pending is Some && pending->Some_0.origin is Some
        && pending->Some_0.reference == original && pending->Some_0.status is Pending
        && pending->Some_0.previous is None && pending->Some_0.material is None
        && pending->Some_0.error is None && pending->Some_0.preparation_retries == 0);
    assert(pending->Some_0.origin->Some_0.originating_fence == 11); // checks pending_skill_installation_rule with skill_material_client::check_pending_skill_installation in store_cases::skill_admission_carries_the_previous_material_and_next_fence
}

}
