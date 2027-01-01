use cma_sandbox_domain::agent_transition::AgentRuntimeEffects;
use cma_sandbox_domain::provenance_records::AgentOrigin;
use cma_sandbox_domain::sandbox::agent_bootstrap::*;
use cma_sandbox_domain::workspace_bootstrap::{BootstrapParent, BootstrapWorkspace};
use vstd::prelude::*;

verus! {

pub fn check_agent_bootstrap_operation(
    origin: &AgentOrigin, agent: BootstrapAgent<'_>, parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects,
) {
    let ghost requested_stop = agent.stop_requested;
    let admitted = agent_bootstrap_operation(origin, agent, parent, effects);
    assert(admitted.is_some() ==> !requested_stop); // checks agent_bootstrap_operation_rule with agent_bootstrap_client::check_agent_bootstrap_operation in workspace_bootstrap::agent_lifecycle_admission_preserves_parent_and_stop_refusals
    if let Some(operation) = admitted {
        assert(match origin {
            AgentOrigin::Lifecycle { operation_id } => operation@ == operation_id@,
            _ => false,
        });
    }
}

pub fn check_agent_bootstrap_lineage(
    origin: &AgentOrigin, agent: BootstrapAgent<'_>, parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects, workspace_id: &str, workspace: BootstrapWorkspace<'_>,
) {
    let ghost owned_workspace = agent.workspace_id;
    let admitted = agent_bootstrap_lineage(origin, agent, parent, effects, workspace_id, workspace);
    assert(admitted.is_some() ==> owned_workspace@ == workspace_id@); // checks agent_bootstrap_lineage_rule with agent_bootstrap_client::check_agent_bootstrap_lineage in workspace_bootstrap::agent_lifecycle_admission_preserves_parent_and_stop_refusals
}

pub fn check_prepared_agent_bootstrap(
    origin: &AgentOrigin, agent: BootstrapAgent<'_>, parent: BootstrapParent<'_>,
    prepared: PreparedAgentState, workspace_id: &str, workspace: BootstrapWorkspace<'_>,
) {
    let ghost warm = prepared.warm_conversation;
    let admitted = prepared_agent_bootstrap(origin, agent, parent, prepared, workspace_id, workspace);
    assert(admitted.is_some() ==> warm); // checks prepared_agent_bootstrap_rule with agent_bootstrap_client::check_prepared_agent_bootstrap in workspace_bootstrap::prepared_agent_keeps_exact_active_parent_and_warm_conversation
    if let Some(operation) = admitted {
        assert(match origin {
            AgentOrigin::Lifecycle { operation_id } => operation@ == operation_id@,
            _ => false,
        });
    }
}

}
