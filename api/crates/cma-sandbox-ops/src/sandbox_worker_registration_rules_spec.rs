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
    &&& entries.subrange(4, 12) == seq![
        Some(AgentTurnTimeout), Some(SandboxReconciliation), Some(Agents),
        Some(AgentTitles), Some(SandboxFundingRenewal), Some(AgentSuggestions),
        Some(Sandboxes), Some(Workspaces),
    ]
}

}
