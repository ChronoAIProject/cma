use crate::lease::lease_facts;

verus! {

pub open spec fn retirement_stop_replay_rule(
    reason: &AgentStopReason, status: AgentStatus, retained_reason: Option<&AgentStopReason>,
    lease: Option<&ActiveOpLease>, sandbox_status: SandboxStatus,
    agent: RetirementStopIdentity<'_>, sandbox: RetirementStopIdentity<'_>, result: bool,
) -> bool {
    let executing_stop = match lease {
        Some(held) => {
            let facts = lease_facts(held);
            facts.1 is StopAgent && facts.7 is Executing
        },
        None => false,
    };
    result == (reason is Owner && status is Stopping
        && retained_reason is Some && retained_reason->0 is SandboxRetired
        && executing_stop && sandbox_status is Retiring
        && agent.sandbox_id@ == sandbox.sandbox_id@ && agent.owner@ == sandbox.owner@)
}

}
