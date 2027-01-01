use super::settlement::pending_skill_due_rule;
use crate::agent_skill_status::AgentSkillInstallStatus;
use cma_types::{clock::utc_text_result, resource_access::has_non_whitespace};

verus! {

pub open spec fn skill_claim_interval_rule(now: Option<u64>, expiry: Option<u64>, allowed: bool) -> bool {
    allowed == (now is Some && expiry is Some && now->Some_0 < expiry->Some_0)
}

pub open spec fn skill_claim_admission_rule<Operation>(
    operation: Option<&Operation>, ready_at: &str, last: Option<&AgentSkillInstallation>,
    prior_expiry: Option<&str>, holder: &str, now: &str, expires_at: &str, allowed: bool,
) -> bool {
    let pending_origin = match last {
        Some(skill) if skill.status is Pending => match &skill.origin {
            Some(origin) => Some(origin),
            None => None,
        },
        _ => None,
    };
    allowed == (has_non_whitespace(holder@)
        && (exists|start: u64, end: u64|
            #[trigger] utc_text_result(now, Some(start))
            && #[trigger] utc_text_result(expires_at, Some(end)) && start < end)
        && pending_skill_due_rule(operation, ready_at, now, pending_origin, prior_expiry, true))
}

}
