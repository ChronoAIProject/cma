//! Issue a numbered Stop or Delete for the original retained Agent slot.
use std::{future::Future, sync::Arc, time::Duration};

use cma_operation_runner::fenced_timeout::{
    ExecError, OperationContext, OperationResource, Outcome, QuiescenceTarget,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    agent_ownership::TrackedLifecycleLease,
    sandbox::{store::SandboxStoreError, Agent},
    AgentId,
};
use layer3_adapter::{
    wire::{
        v4::{
            MutationProvenance, PurgeAgentSlotPayload, PurgeAgentSlotRequest, RuntimeIdentity,
            StopAgentPayload, StopAgentRequest, WorktreeTarget,
        },
        FencedRequest,
    },
    AgentSlot,
};

use super::{
    scoped_control_rules::{
        scoped_control_retained_binding, scoped_stop_delete_admission, scoped_stop_delete_budget,
        stop_delete_parent_action, AgentControlContext, AgentControlKind, AgentControlTarget,
        ScopedStopDeleteAdmission, StopDeleteParent,
    },
    support::AgentContext,
};

pub struct ScopedStopDeleteTarget<'a> {
    pub operation: &'a OperationContext,
    pub agent: &'a Agent,
    pub worktree: &'a WorktreeTarget,
    pub home_identity: &'a str,
}

pub trait ScopedStopDeletePort: Sync {
    #[expect(
        clippy::result_unit_err,
        reason = "Failed tracking uses the existing stale-fence disposition"
    )]
    fn track(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<Arc<TrackedLifecycleLease>>, ()>;

    fn context(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> impl Future<Output = Result<AgentContext, SandboxStoreError>> + Send;

    fn clock_ms(&self) -> Option<i64>;

    fn confirm(
        &self,
        tracked: Option<&TrackedLifecycleLease>,
        lease: &ActiveOpLease,
    ) -> Result<ActiveOpLease, SandboxStoreError>;

    fn fence(&self, agent: &AgentId, generation: Option<u64>, fence: u64);

    fn stop(
        &self,
        target: &ScopedStopDeleteTarget<'_>,
        context: &AgentContext,
        tracked: Option<&TrackedLifecycleLease>,
        request: StopAgentRequest,
        timeout: Duration,
    ) -> impl Future<Output = Result<Outcome, ExecError<SandboxStoreError>>> + Send;

    fn delete(
        &self,
        target: &ScopedStopDeleteTarget<'_>,
        context: &AgentContext,
        request: PurgeAgentSlotRequest,
        timeout: Duration,
    ) -> impl Future<Output = Result<Outcome, ExecError<SandboxStoreError>>> + Send;
}

// formal: blocked — Bind the original slot and retained parents, then fence and dispatch only under a positive custody window. | Store, runtime and registry effects | scoped_stop_delete_admission, scoped_control_binding, stop_delete_parent_action, scoped_stop_delete_budget | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
pub async fn dispatch_scoped_stop_delete(
    port: &impl ScopedStopDeletePort,
    target: ScopedStopDeleteTarget<'_>,
) -> Result<Outcome, ExecError<SandboxStoreError>> {
    let lease = &target.operation.lease;
    let OperationResource::Agent(agent_id) = &target.operation.resource else {
        return Err(ExecError::MismatchedProof);
    };
    let QuiescenceTarget::AgentSlot {
        runtime_id,
        boot_id,
        slot,
        authority_fence,
    } = &target.operation.quiescence_target
    else {
        return Err(ExecError::MismatchedProof);
    };
    let admission = scoped_stop_delete_admission(
        lease.op_kind,
        lease.phase,
        agent_id,
        lease.op_fence,
        Some((slot, *authority_fence)),
    );
    let (tracked, kind) = match admission {
        ScopedStopDeleteAdmission::TrackStop => {
            let tracked = match port.track(target.agent, lease) {
                Ok(tracked) => tracked,
                Err(()) => return Ok(Outcome::StaleFence),
            };
            (tracked, AgentControlKind::Stop)
        }
        ScopedStopDeleteAdmission::Delete => (None, AgentControlKind::Delete),
        ScopedStopDeleteAdmission::Refuse => return Err(ExecError::MismatchedProof),
    };
    let context = port.context(target.agent, lease).await?;
    if !scoped_control_retained_binding(
        &AgentControlTarget {
            runtime: runtime_id,
            boot: boot_id,
            generation: target.operation.runtime_generation,
            workspace_name: &target.worktree.workspace,
            worktree_name: &target.worktree.name,
            agent: target.agent.id.as_str(),
        },
        &AgentControlContext {
            runtime: context.sandbox.runtime.as_ref().map(|binding| {
                (
                    binding.runtime_id.as_str(),
                    binding.boot_id.as_deref(),
                    binding.provision_generation,
                )
            }),
            workspace_name: &context.workspace.name,
            worktree_name: &context.worktree.name,
            agent: context.worktree.agent_id.as_ref().map(|id| id.as_str()),
        },
        target.home_identity,
        || {
            context
                .sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .and_then(|home| home.identity().ok())
        },
    ) {
        return Ok(Outcome::Superseded);
    }
    match stop_delete_parent_action(
        kind,
        context.workspace.status.as_str(),
        context.sandbox.status.as_str(),
    ) {
        StopDeleteParent::Dispatch => {}
        StopDeleteParent::Superseded => return Ok(Outcome::Superseded),
        StopDeleteParent::AwaitQuiescence => return Ok(Outcome::AwaitingQuiescence),
    }
    let now_ms = port.clock_ms().ok_or(ExecError::InvalidDeadline)?;
    let current = port.confirm(tracked.as_deref(), lease)?;
    let Some(remaining) = scoped_stop_delete_budget(
        tracked.is_some(),
        now_ms,
        lease.deadline_at_ms,
        current.lease_until_ms,
    ) else {
        return Ok(Outcome::AwaitingQuiescence);
    };
    port.fence(
        &AgentId(agent_id.to_owned()),
        target.agent.conversation.runtime_generation,
        lease.op_fence,
    );
    let timeout = Duration::from_millis(remaining);
    let provenance = MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: target.agent.sandbox_id.to_string(),
            generation: target.operation.runtime_generation,
            home_identity: target.home_identity.to_owned(),
            boot_id: boot_id.clone(),
        },
        workspace_id: Some(target.agent.workspace_id.to_string()),
    };
    let keys = lease.effect_keys(agent_id);
    match admission {
        ScopedStopDeleteAdmission::TrackStop => {
            let request = FencedRequest::new_v4(
                lease.op_fence,
                StopAgentPayload {
                    rt_op_id: keys.supervisor_operation_key("stop_agent").to_string(),
                    slot: AgentSlot::new(agent_id),
                },
                provenance,
            );
            port.stop(&target, &context, tracked.as_deref(), request, timeout)
                .await
        }
        ScopedStopDeleteAdmission::Delete => {
            let request = FencedRequest::new_v4(
                lease.op_fence,
                PurgeAgentSlotPayload {
                    rt_op_id: keys
                        .supervisor_operation_key("purge_agent_slot")
                        .to_string(),
                    slot: AgentSlot::new(agent_id),
                    worktree: Some(target.worktree.clone()),
                },
                provenance,
            );
            port.delete(&target, &context, request, timeout).await
        }
        ScopedStopDeleteAdmission::Refuse => Err(ExecError::MismatchedProof),
    }
}
