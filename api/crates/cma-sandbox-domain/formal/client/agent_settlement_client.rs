use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;
use cma_sandbox_domain::agent_work::{ordinary_agent_settled, pending_skill_due, pending_skill_record};
use vstd::prelude::*;

verus! {

pub fn check_pending_skill(skill: &u64) {
    let pending = pending_skill_record(Some((skill, AgentSkillInstallStatus::Pending)));
    let installed = pending_skill_record(Some((skill, AgentSkillInstallStatus::Installed)));
    assert(pending == Some(skill) && installed is None); // checks last_pending_skill_rule with agent_settlement_client::check_pending_skill in ordinary_work_facts::last_skill_and_custody_control_scheduling
}

pub fn check_agent_settled(skill: &u64) {
    let settled = ordinary_agent_settled::<u64, u64, u64>(None, &[], None, None);
    let pending = ordinary_agent_settled::<u64, u64, u64>(None, &[], None, Some(skill));
    assert(settled && !pending); // checks ordinary_settled_rule with agent_settlement_client::check_agent_settled in ordinary_work_facts::last_skill_and_custody_control_scheduling
}

pub fn check_pending_skill_due(lease: &u64, now: &str, origin: &u64) {
    let held = pending_skill_due(Some(lease), now, now, Some(origin), Some(now));
    let idle = pending_skill_due::<u64, u64>(None, now, now, Some(origin), Some(now));
    assert(!held && idle); // checks pending_skill_due_rule with agent_settlement_client::check_pending_skill_due in ordinary_work_facts::last_skill_and_custody_control_scheduling
}

}
