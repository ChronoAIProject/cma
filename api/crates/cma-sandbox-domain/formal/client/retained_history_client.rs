use cma_sandbox_domain::agent_skill_records::history::{
    fresh_catalogue_skill, valid_installed_skill_material, valid_skill_history, valid_skill_origin,
    valid_skill_replacement, valid_skill_retry, valid_skill_status,
};
use cma_sandbox_domain::agent_skill_records::{
    AgentSkillAdmissionOrigin, AgentSkillInstallStatus, AgentSkillInstallation,
};
use cma_sandbox_domain::agent_work::ResolvedAgentSkill;
use cma_sandbox_domain::profiles::SkillRef;
use cma_types::SkillId;
use vstd::prelude::*;

verus! {

pub fn check_skill_origin(origin: &AgentSkillAdmissionOrigin)
    requires origin.originating_fence == 0,
{
    let absent = valid_skill_origin(None, 0, 4);
    let zero_fence = valid_skill_origin(Some(origin), 0, 4);
    assert(absent && !zero_fence); // checks retained_skill_origin_rule with retained_history_client::check_skill_origin in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_skill_retry(archive: &ResolvedAgentSkill) {
    let first_attempt = valid_skill_retry(0, None, 3);
    let fresh_retry = valid_skill_retry(1, None, 3);
    let replacement_retry = valid_skill_retry(2, Some(archive), 3);
    let exhausted = valid_skill_retry(3, Some(archive), 3);
    assert(first_attempt && !fresh_retry && replacement_retry && !exhausted); // checks retained_skill_retry_rule with retained_history_client::check_skill_retry in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_skill_status() {
    let last = valid_skill_status(AgentSkillInstallStatus::Pending, 3, 4, None, None);
    let earlier = valid_skill_status(AgentSkillInstallStatus::Pending, 2, 4, None, None);
    let missing_archive = valid_skill_status(AgentSkillInstallStatus::Installed, 3, 4, None, None);
    let missing_error = valid_skill_status(AgentSkillInstallStatus::Failed, 3, 4, None, None);
    assert(last && !earlier && !missing_archive && !missing_error); // checks retained_skill_status_rule with retained_history_client::check_skill_status in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_fresh_catalogue_skill(
    empty_profile: &[SkillRef],
    earlier: &[AgentSkillInstallation],
    id: &SkillId,
)
    requires
        empty_profile@.len() == 0,
        earlier@.len() == 1,
        earlier@[0].reference.id.0@ == id.0@,
{
    let reused = fresh_catalogue_skill(empty_profile, earlier, id);
    assert(!reused); // checks fresh_catalogue_skill_rule with retained_history_client::check_fresh_catalogue_skill in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_skill_replacement(
    profile: &[SkillRef],
    earlier: &[AgentSkillInstallation],
    reference: &SkillRef,
)
    requires profile@.len() == 1, profile@[0].id.0@ == reference.id.0@,
{
    let missing_previous = valid_skill_replacement(profile, earlier, None, reference, None);
    assert(!missing_previous); // checks retained_replacement_rule with retained_history_client::check_skill_replacement in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_installed_skill_material(reference: &SkillRef, archive: &ResolvedAgentSkill)
    requires reference.id.0@ != archive.id.0@,
{
    let absent = valid_installed_skill_material(reference, None);
    let foreign = valid_installed_skill_material(reference, Some(archive));
    assert(absent && !foreign); // checks installed_skill_material_rule with retained_history_client::check_installed_skill_material in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

pub fn check_skill_history(profile: &[SkillRef], history: &[AgentSkillInstallation])
    requires history@.len() == 129,
{
    let accepted = valid_skill_history(profile, history, None, 4, 3);
    assert(!accepted); // checks retained_skill_history_rule with retained_history_client::check_skill_history in skill_material::retained_skill_history_checks_attempt_identity_material_and_status
}

}
