//! Prepare the request and exact retained target for a numbered Restart.

use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::{AgentRestartSource, AgentRuntimeLineage, SandboxStoreError},
    Agent, Sandbox,
};
use layer3_adapter::codex::render_launch;
use layer3_adapter::wire::v4::{
    AgentProcessPlan, MutationProvenance, ReopenAgent, RestartAgentPayload, RestartAgentRequest,
    RuntimeIdentity, StopAgentPayload,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::{AdapterError, AgentOpenRequest, AgentSlot, ConversationId};

use super::restart_rules::{
    admits_agent_restart, restart_rollback_target_matches, restart_stop_fence,
    RestartRollbackTarget,
};

#[expect(
    clippy::result_large_err,
    reason = "Preserve the legacy adapter contract"
)]
// formal: blocked — Carry the admitted Agent, conversation and receiver to the Restart request. | legacy AgentRestartSource, wire FencedRequest, render_launch and DeterministicKeyTree | admits_agent_restart proves the phase and fence before constructing the payload. | worker_custody::restart_request_preserves_the_admitted_source
pub fn restart_request(
    agent: &Agent,
    source: &AgentRestartSource,
    lease: &ActiveOpLease,
    attachment: &AgentOpenRequest,
) -> Result<RestartAgentRequest, AdapterError> {
    let originating_fence = lease.originating_fence();
    if !admits_agent_restart(
        lease.op_kind == MajorOpKind::RestartAgent,
        lease.phase == OpExecPhase::Executing,
        originating_fence,
        lease.op_fence,
    ) {
        return Err(AdapterError::Rejected(
            "invalid admitted Agent Restart fence".into(),
        ));
    }
    let launch = render_launch(attachment)?;
    Ok(FencedRequest::new_v4(
        lease.op_fence,
        RestartAgentPayload {
            rt_op_id: lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("restart_agent")
                .to_string(),
            agent: ReopenAgent {
                agent_id: launch.agent_id,
                conversation_id: ConversationId::new(source.conversation_id.clone()),
                cwd: launch.cwd,
                home: launch.home,
                launch: AgentProcessPlan {
                    program: launch.program,
                    args: launch.args,
                    env: launch.env,
                },
            },
        },
        MutationProvenance {
            originating_fence,
            runtime: runtime_identity(source.runtime()),
            workspace_id: Some(agent.workspace_id.to_string()),
        },
    ))
}

// formal: blocked — Project the exact runtime lineage to the provider wire type. | legacy AgentRuntimeLineage, SandboxId and owned String | Copy generation, sandbox, home and boot from the original lineage. | worker_custody::restart_request_preserves_the_admitted_source
pub fn runtime_identity(value: &AgentRuntimeLineage) -> RuntimeIdentity {
    RuntimeIdentity {
        sandbox_id: value.sandbox_id.to_string(),
        generation: value.generation,
        home_identity: value.home_identity.clone(),
        boot_id: value.boot_id.clone(),
    }
}

// formal: blocked — Match the current worktree and original retained boot before rollback. | legacy Sandbox storage attachment and wire RuntimeIdentity | restart_rollback_target_matches checks the exact values observed on the parent and worktree. | worker_custody::restart_rollback_uses_only_the_original_boot
pub fn rollback_target_matches(
    sandbox: &Sandbox,
    worktree_revision: u64,
    source: &AgentRestartSource,
    pin: &RuntimeIdentity,
) -> bool {
    let binding = sandbox
        .runtime
        .as_ref()
        .map(|binding| (binding.boot_id.as_deref(), binding.provision_generation));
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok());
    restart_rollback_target_matches(
        RestartRollbackTarget {
            boot: &pin.boot_id,
            generation: pin.generation,
            worktree_revision: source.worktree_revision,
            home: &pin.home_identity,
        },
        binding,
        worktree_revision,
        home_identity.as_deref(),
    )
}

// formal: blocked — Build the numbered rollback Stop for the admitted Agent and runtime. | legacy ActiveOpLease and wire StopAgentPayload with DeterministicKeyTree | restart_stop_fence proves use of exactly the following fence. | worker_custody::restart_request_preserves_the_admitted_source
pub fn restart_rollback_request(
    agent: &Agent,
    lease: &ActiveOpLease,
    pin: RuntimeIdentity,
) -> Result<FencedRequest<StopAgentPayload>, SandboxStoreError> {
    let authority_fence = restart_stop_fence(lease.op_fence).ok_or(SandboxStoreError::Conflict)?;
    Ok(FencedRequest::new_v4(
        authority_fence,
        StopAgentPayload {
            rt_op_id: lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("restart_rollback_stop")
                .to_string(),
            slot: AgentSlot::new(agent.id.as_str()),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: pin,
            workspace_id: Some(agent.workspace_id.to_string()),
        },
    ))
}
