use cma_sandbox_domain::agent_skill_records::AgentSkillInstallation;
use cma_sandbox_domain::agent_work::skill_claim::{skill_claim_allowed, skill_claim_interval_allowed};
use vstd::prelude::*;

verus! {

pub fn check_skill_claim_interval() {
    let equal = skill_claim_interval_allowed(Some(10), Some(10));
    let valid = skill_claim_interval_allowed(Some(10), Some(11));
    let unparsed = skill_claim_interval_allowed(None, Some(11));
    assert(!equal && valid && !unparsed); // checks skill_claim_interval_rule with skill_claim_client::check_skill_claim_interval in ordinary_work_facts::skill_claim_refuses_before_changing_lease_or_fence
}

pub fn check_skill_claim_allowed<Operation>(operation: &Operation) {
    let refused = skill_claim_allowed(
        Some(operation),
        "1970-01-01T00:00:00Z",
        None::<&AgentSkillInstallation>,
        None,
        "holder",
        "1970-01-01T00:00:00Z",
        "1970-01-01T00:00:01Z",
    );
    assert(!refused); // checks skill_claim_admission_rule with skill_claim_client::check_skill_claim_allowed in ordinary_work_facts::skill_claim_refuses_before_changing_lease_or_fence
}

}
