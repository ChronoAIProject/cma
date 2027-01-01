use crate::lease::lease_facts;

verus! {

pub open spec fn retired_cleanup_agent_rule(
    status: AgentStatus,
    lease: Option<&ActiveOpLease>,
    empty_queue: bool,
    agent: RetirementStopIdentity<'_>,
    sandbox: RetirementStopIdentity<'_>,
    result: Result<(), RetiredCleanupRefusal>,
) -> bool {
    let deleting = status is Deleting && match lease {
        Some(held) => lease_facts(held).1 is DeleteAgent && lease_facts(held).7 is Executing,
        None => false,
    };
    let lineage = agent.sandbox_id@ == sandbox.sandbox_id@ && agent.owner@ == sandbox.owner@;
    &&& ((result is Err && result->Err_0 is AgentState) <==> !deleting)
    &&& ((result is Err && result->Err_0 is QueuedInput) <==> deleting && !empty_queue)
    &&& ((result is Err && result->Err_0 is LineageMismatch) <==> deleting && empty_queue && !lineage)
    &&& ((result == Ok(())) <==> deleting && empty_queue && lineage)
}

pub open spec fn retired_cleanup_parent_rule(
    status: SandboxStatus,
    retirement_stamp: bool,
    bound: bool,
    suspended: bool,
    provisioning: bool,
    lease: Option<&ActiveOpLease>,
    result: bool,
) -> bool {
    result == (status is Retired && retirement_stamp && !(bound || suspended || provisioning)
        && match lease {
            None => true,
            Some(held) => lease_facts(held).1 is RetireSandbox,
        })
}

}
