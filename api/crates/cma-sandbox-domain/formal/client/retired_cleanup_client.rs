use cma_sandbox_domain::agent_retirement_stop::RetirementStopIdentity;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};
use cma_sandbox_domain::store::retired_cleanup::{
    RetiredCleanupRefusal, check_retired_cleanup_agent, retired_cleanup_parent_observation,
};
use vstd::prelude::*;

verus! {

pub fn check_agent(
    lease: Option<&ActiveOpLease>,
    owner: &str,
    expected: &str,
) {
    proof { reveal_strlit("sandbox"); reveal_strlit("owner"); }
    let absent = check_retired_cleanup_agent(
        AgentStatus::Deleting,
        None,
        false,
        RetirementStopIdentity { sandbox_id: "sandbox", owner: "owner" },
        RetirementStopIdentity { sandbox_id: "sandbox", owner: "owner" },
    );
    assert(absent is Err && absent->Err_0 is AgentState); // checks retired_cleanup_agent_rule with retired_cleanup_client::check_agent in retired_cleanup_authority::child_refusal_precedes_retired_parent_check
    let result = check_retired_cleanup_agent(
        AgentStatus::Deleting,
        lease,
        true,
        RetirementStopIdentity { sandbox_id: "sandbox", owner },
        RetirementStopIdentity { sandbox_id: "sandbox", owner: expected },
    );
    assert(result is Ok ==> owner@ == expected@);
    let deleting = ActiveOpLease::successor(
        None, "delete".to_owned(), MajorOpKind::DeleteAgent, "member".to_owned(), 1,
    );
    if let Some(deleting) = deleting {
        let result = check_retired_cleanup_agent(
            AgentStatus::Deleting,
            Some(&deleting),
            true,
            RetirementStopIdentity { sandbox_id: "sandbox", owner: "owner" },
            RetirementStopIdentity { sandbox_id: "sandbox", owner: "owner" },
        );
        assert(result is Ok);
    }
}

pub fn check_parent(status: SandboxStatus, stamp: bool, lease: Option<&ActiveOpLease>) {
    let retired = retired_cleanup_parent_observation(SandboxStatus::Retired, true, false, false, false, None);
    let live = retired_cleanup_parent_observation(SandboxStatus::Retired, true, true, false, false, None);
    assert(retired && !live); // checks retired_cleanup_parent_rule with retired_cleanup_client::check_parent in retired_cleanup_authority::parent_requires_terminal_retirement_evidence
    let result = retired_cleanup_parent_observation(status, stamp, false, false, false, lease);
    assert(result ==> status is Retired && stamp);
}

}
