use cma_sandbox_ops::sandbox_worker_registration_rules::{sandbox_worker_registrations, SandboxWorkerRegistration::*};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_worker_registrations_rule() {
    let all = sandbox_worker_registrations(true, true, true, true);
    let empty = sandbox_worker_registrations(false, false, false, false);
    let mixed = sandbox_worker_registrations(false, true, false, true);
    let ghost exact = all@[0] == Some(InlineLifecycle)
        && all@[1] == Some(AgentCapacityRecovery)
        && all@[2] == Some(SandboxRetirementWakes)
        && all@[3] == Some(AgentStaleTurnReconciliation)
        && all@[4] == Some(AgentTurnTimeout)
        && all@[5] == Some(SandboxReconciliation)
        && all@[6] == Some(Agents)
        && all@[7] == Some(AgentTitles)
        && all@[8] == Some(SandboxFundingRenewal)
        && all@[9] == Some(AgentSuggestions)
        && all@[10] == Some(Sandboxes)
        && all@[11] == Some(Workspaces)
        && empty@[0] == None
        && empty@[1] == None
        && empty@[2] == None
        && empty@[3] == None
        && empty@[4] == Some(AgentTurnTimeout)
        && empty@[5] == Some(SandboxReconciliation)
        && empty@[6] == Some(Agents)
        && empty@[7] == Some(AgentTitles)
        && empty@[8] == Some(SandboxFundingRenewal)
        && empty@[9] == Some(AgentSuggestions)
        && empty@[10] == Some(Sandboxes)
        && empty@[11] == Some(Workspaces)
        && mixed@[0] == None
        && mixed@[1] == Some(AgentCapacityRecovery)
        && mixed@[2] == None
        && mixed@[3] == Some(AgentStaleTurnReconciliation)
        && mixed@[4] == Some(AgentTurnTimeout)
        && mixed@[5] == Some(SandboxReconciliation)
        && mixed@[6] == Some(Agents)
        && mixed@[7] == Some(AgentTitles)
        && mixed@[8] == Some(SandboxFundingRenewal)
        && mixed@[9] == Some(AgentSuggestions)
        && mixed@[10] == Some(Sandboxes)
        && mixed@[11] == Some(Workspaces);
    assert(exact); // checks sandbox_worker_registrations_rule with check_sandbox_worker_registrations_rule in lifecycle_readiness::sandbox_worker_roster_keeps_the_original_order
}

}
