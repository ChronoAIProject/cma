use crate::agent_transition::agent_runtime_effects_rule;
use crate::workspace_bootstrap::{lifecycle_bootstrap_decision, workspace_bootstrap_lineage_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn agent_bootstrap_operation_rule(
    origin: &AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects,
    result: Option<&str>,
) -> bool {
    match origin {
        AgentOrigin::Lifecycle { operation_id } => {
            let same_parent = (agent.owner@, agent.sandbox_id@) == (parent.owner@, parent.sandbox_id@);
            let eligible = agent.status is Starting && !agent.stop_requested
                && (agent.lease is None || agent.lease == Some((MajorOpKind::StartAgent, OpExecPhase::Executing)))
                && agent_runtime_effects_rule(origin, effects, true);
            let admitted = match parent.lifecycle {
                Some(retained) => retained.origin_operation@ == operation_id@
                    && lifecycle_bootstrap_decision(
                        parent.status, parent.sandbox_id.spec_bytes(), retained.origin_operation,
                        Some(retained), true,
                    ),
                None => false,
            };
            if same_parent && eligible && admitted {
                result is Some && result->Some_0@ == operation_id@
            } else {
                result is None
            }
        },
        _ => result is None,
    }
}

pub open spec fn agent_bootstrap_lineage_rule(
    origin: &AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    effects: AgentRuntimeEffects,
    workspace_id: &str,
    workspace: BootstrapWorkspace<'_>,
    result: Option<&str>,
) -> bool {
    if agent.workspace_id@ == workspace_id@ && workspace_bootstrap_lineage_rule(parent, workspace, true) {
        agent_bootstrap_operation_rule(origin, agent, parent, effects, result)
    } else {
        result is None
    }
}

pub open spec fn prepared_agent_bootstrap_rule(
    origin: &AgentOrigin,
    agent: BootstrapAgent<'_>,
    parent: BootstrapParent<'_>,
    prepared: PreparedAgentState,
    workspace_id: &str,
    workspace: BootstrapWorkspace<'_>,
    result: Option<&str>,
) -> bool {
    match (origin, parent.lifecycle) {
        (AgentOrigin::Lifecycle { operation_id }, Some(lifecycle)) => {
            let parent_ready = (parent.status is Active) && !lifecycle.has_suspension
                && !lifecycle.retired && !lifecycle.failed && lifecycle.origin_operation@ == operation_id@;
            let matching_lineage = (agent.owner@, agent.sandbox_id@, agent.workspace_id@)
                == (parent.owner@, parent.sandbox_id@, workspace_id@)
                && (workspace.status is Ready) && workspace_bootstrap_lineage_rule(parent, workspace, true);
            let agent_ready = (agent.status is Starting) && !agent.stop_requested
                && agent.lease == Some((MajorOpKind::StartAgent, OpExecPhase::Executing))
                && prepared.warm_conversation && !(prepared.ready || prepared.failed || prepared.stopped
                    || prepared.deleted || prepared.active_turn || prepared.operation);
            if parent_ready && matching_lineage && agent_ready {
                result is Some && result->Some_0@ == operation_id@
            } else {
                result is None
            }
        },
        _ => result is None,
    }
}

}
