verus! {

pub open spec fn sandbox_worker_registrations_rule(
    inline: bool, capacity: bool, retirement: bool, stale: bool,
    result: [Option<SandboxWorkerRegistration>; 12],
) -> bool {
    use SandboxWorkerRegistration::*;
    let entries = result@;
    &&& (entries[0] == Some(InlineLifecycle) <==> inline)
    &&& (entries[0].is_none() <==> !inline)
    &&& (entries[1] == Some(AgentCapacityRecovery) <==> capacity)
    &&& (entries[1].is_none() <==> !capacity)
    &&& (entries[2] == Some(SandboxRetirementWakes) <==> retirement)
    &&& (entries[2].is_none() <==> !retirement)
    &&& (entries[3] == Some(AgentStaleTurnReconciliation) <==> stale)
    &&& (entries[3].is_none() <==> !stale)
    &&& entries[4] == Some(AgentTurnTimeout)
    &&& entries[5] == Some(SandboxReconciliation)
    &&& entries[6] == Some(Agents)
    &&& entries[7] == Some(AgentTitles)
    &&& entries[8] == Some(SandboxFundingRenewal)
    &&& entries[9] == Some(AgentSuggestions)
    &&& entries[10] == Some(Sandboxes)
    &&& entries[11] == Some(Workspaces)
}

}
