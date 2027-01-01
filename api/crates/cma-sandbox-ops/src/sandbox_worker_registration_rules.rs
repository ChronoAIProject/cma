//! Select the exact ordered Sandbox worker registrations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_worker_registration_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxWorkerRegistration {
    InlineLifecycle,
    AgentCapacityRecovery,
    SandboxRetirementWakes,
    AgentStaleTurnReconciliation,
    AgentTurnTimeout,
    SandboxReconciliation,
    Agents,
    AgentTitles,
    SandboxFundingRenewal,
    AgentSuggestions,
    Sandboxes,
    Workspaces,
}

/// Rule — Register every original worker in order and omit only absent optional components.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_worker_registrations_rule(inline, capacity, retirement, stale, result)))]
pub fn sandbox_worker_registrations(
    inline: bool,
    capacity: bool,
    retirement: bool,
    stale: bool,
) -> [Option<SandboxWorkerRegistration>; 12] {
    use SandboxWorkerRegistration::*;
    [
        if inline { Some(InlineLifecycle) } else { None },
        if capacity { Some(AgentCapacityRecovery) } else { None },
        if retirement { Some(SandboxRetirementWakes) } else { None },
        if stale { Some(AgentStaleTurnReconciliation) } else { None },
        Some(AgentTurnTimeout),
        Some(SandboxReconciliation),
        Some(Agents),
        Some(AgentTitles),
        Some(SandboxFundingRenewal),
        Some(AgentSuggestions),
        Some(Sandboxes),
        Some(Workspaces),
    ]
}
