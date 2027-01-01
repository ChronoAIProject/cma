use crate::agent_skill_status::AgentSkillInstallStatus;
use crate::store::runtime_activity::activity_ids_ordered;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("settlement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures last_pending_skill_rule(last, result)))]
pub fn pending_skill_record<Skill>(last: Option<(&Skill, AgentSkillInstallStatus)>) -> Option<&Skill> {
    match last {
        Some((skill, AgentSkillInstallStatus::Pending)) => Some(skill),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_settled_rule(
    operation, cleanup, cleanup_at, pending, result
)))]
pub fn ordinary_agent_settled<Operation, Debt, Skill>(
    operation: Option<&Operation>,
    cleanup: &[Debt],
    cleanup_at: Option<&str>,
    pending: Option<&Skill>,
) -> bool {
    operation.is_none()
        && cleanup.is_empty()
        && cleanup_at.is_none()
        && pending.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_skill_due_rule(
    operation, ready, now, origin, expiry, result
)))]
pub fn pending_skill_due<Operation, Origin>(
    operation: Option<&Operation>,
    ready: &str,
    now: &str,
    origin: Option<&Origin>,
    expiry: Option<&str>,
) -> bool {
    operation.is_none()
        && !activity_ids_ordered(now.as_bytes(), ready.as_bytes())
        && origin.is_some()
        && match expiry {
            None => true,
            Some(expires) => !activity_ids_ordered(now.as_bytes(), expires.as_bytes()),
        }
}
