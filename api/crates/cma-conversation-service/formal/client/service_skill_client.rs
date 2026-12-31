use vstd::prelude::*;
use cma_conversation_service::service_skill::rules::*;
use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;
use cma_sandbox_domain::profiles::SkillSource;

verus! {

pub fn check_pending_skill_reference() {
    let stored = Skill { id: "research", source: SkillSource::Ornn, version: Some("1") };
    let installed = pending_skill_reference(Some((stored, AgentSkillInstallStatus::Installed)));
    assert(installed is None); // checks pending_skill_reference_rule with service_skill_client::check_pending_skill_reference in service_skill::skill_admission_keeps_retry_and_upgrade_order
    let pending = pending_skill_reference(Some((stored, AgentSkillInstallStatus::Pending)));
    assert(pending == Some(stored));
}

pub fn check_first_skill_reference() {
    let first = Skill { id: "research", source: SkillSource::Ornn, version: Some("1") };
    let second = Skill { version: Some("2"), ..first };
    let foreign = Skill { id: "diagram", ..first };
    proof! { reveal_strlit("research"); reveal_strlit("diagram"); }
    let found = first_skill_reference("research", &[foreign, first, second]);
    assert(found == Some(first)); // checks first_skill_reference_rule with service_skill_client::check_first_skill_reference in service_skill::skill_admission_keeps_retry_and_upgrade_order
    let absent = first_skill_reference("research", &[foreign]);
    assert(absent is None);
}

pub fn check_same_skill(left: Skill<'_>, right: Skill<'_>) {
    let first = Skill { id: "research", source: SkillSource::Ornn, version: Some("1") };
    let second = Skill { id: "research", source: SkillSource::Ornn, version: Some("2") };
    proof! { reveal_strlit("1"); reveal_strlit("2"); }
    let denied = same_skill(first, second);
    assert(!denied); // checks same_skill_rule with service_skill_client::check_same_skill in service_skill::skill_admission_keeps_retry_and_upgrade_order
    let accepted = same_skill(first, first);
    assert(accepted);
    let result = same_skill(left, right);
    assert(result ==> left.id@ == right.id@ && left.source == right.source);
    if result {
        match (left.version, right.version) {
            (Some(left), Some(right)) => assert(left@ == right@),
            (None, None) => {},
            _ => assert(false),
        }
    }
}

pub fn check_skill_plan(request: Skill<'_>, history: SkillHistory<'_>, upgrades: bool) {
    let first = Skill { id: "research", source: SkillSource::Ornn, version: Some("1") };
    let stored = SkillHistory { pending: Some(first), installed: None, first_attempt: None,
        profile: None, distinct: 32, attempts: 128, idle: false };
    let current = skill_plan(first, stored, false);
    assert(current == SkillPlan::Current); // checks skill_plan_rule with service_skill_client::check_skill_plan in service_skill::skill_admission_keeps_retry_and_upgrade_order
    let refused = skill_plan(first, SkillHistory { pending: None, idle: true, ..stored }, true);
    assert(refused == SkillPlan::Capacity);
    let result = skill_plan(request, history, upgrades);
    assert(result is Admit ==> history.idle && history.attempts < 128);
    assert(result is UpgradeDisabled ==> !upgrades && history.installed is Some);
    assert(result is Busy ==> !history.idle);
    assert(result is HistoryFull ==> history.attempts >= 128);
}

}
