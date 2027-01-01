use cma_sandbox_ops::sandbox_worker_registration_rules::{sandbox_worker_registrations, SandboxWorkerRegistration::*};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_worker_registrations_rule() {
    let all = sandbox_worker_registrations(true, true, true, true);
    let empty = sandbox_worker_registrations(false, false, false, false);
    let mixed = sandbox_worker_registrations(false, true, false, true);
    let ghost suffix = seq![
        Some(AgentTurnTimeout), Some(SandboxReconciliation), Some(Agents),
        Some(AgentTitles), Some(SandboxFundingRenewal), Some(AgentSuggestions),
        Some(Sandboxes), Some(Workspaces),
    ];
    let ghost exact = all@.subrange(4, 12) == suffix
        && all@[0] == Some(InlineLifecycle)
        && all@[1] == Some(AgentCapacityRecovery)
        && all@[2] == Some(SandboxRetirementWakes)
        && all@[3] == Some(AgentStaleTurnReconciliation)
        && empty@.subrange(0, 4) == seq![None, None, None, None]
        && empty@.subrange(4, 12) == suffix
        && mixed@.subrange(0, 4) == seq![None, Some(AgentCapacityRecovery), None, Some(AgentStaleTurnReconciliation)]
        && mixed@.subrange(4, 12) == suffix;
    assert(exact); // checks sandbox_worker_registrations_rule with check_sandbox_worker_registrations_rule in lifecycle_readiness::sandbox_worker_roster_keeps_the_original_order
}

}
