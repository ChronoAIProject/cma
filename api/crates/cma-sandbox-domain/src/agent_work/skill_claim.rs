use super::settlement::{pending_skill_due, pending_skill_record};
use crate::agent_skill_records::AgentSkillInstallation;
use cma_types::{nonblank, seconds_from_rfc3339};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("skill_claim_spec.rs");

/// Compare the two parsed UTC observations before admitting a claim.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures skill_claim_interval_rule(
    now, expiry, allowed
)))]
pub fn skill_claim_interval_allowed(now: Option<u64>, expiry: Option<u64>) -> bool {
    match (now, expiry) {
        (Some(start), Some(end)) => start < end,
        _ => false,
    }
}

/// A skill claim needs a holder, a strictly later expiry and due retained work.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures skill_claim_admission_rule(
    operation, ready_at, last, prior_expiry, holder, now, expires_at, allowed
)))]
pub fn skill_claim_allowed<Operation>(
    operation: Option<&Operation>,
    ready_at: &str,
    last: Option<&AgentSkillInstallation>,
    prior_expiry: Option<&str>,
    holder: &str,
    now: &str,
    expires_at: &str,
) -> bool {
    if !nonblank(holder) {
        return false;
    }
    let now_seconds = seconds_from_rfc3339(now);
    let expiry_seconds = seconds_from_rfc3339(expires_at);
    if !skill_claim_interval_allowed(now_seconds, expiry_seconds) {
        return false;
    }
    let observed = match last {
        None => None,
        Some(skill) => Some((skill, skill.status)),
    };
    let origin = match pending_skill_record(observed) {
        None => None,
        Some(skill) => skill.origin.as_ref(),
    };
    pending_skill_due(operation, ready_at, now, origin, prior_expiry)
}
