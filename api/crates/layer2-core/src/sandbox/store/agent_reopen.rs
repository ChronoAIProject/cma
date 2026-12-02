use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus};
use crate::seconds_from_rfc3339;

use super::{SandboxMutationGuard, SandboxStoreError};

/// The checkpoint observed before dispatch, paired with the owner that
/// returned the refusal. Parking must compare it in the lifecycle transaction.
#[derive(Debug, Clone)]
pub struct ReopenRefusalFence {
    pub agent_id: crate::AgentId,
    pub agent_revision: u64,
    pub checkpoint: Option<Box<super::AgentMessageCheckpoint>>,
    pub owner: Option<crate::agent_ownership::OwnershipToken>,
    pub released: Option<layer3_adapter::ReleasedRuntime>,
}

/// Authority for recording replacement output before publishing a reopened Agent.
/// Stores must validate and write-fence the parent in the checkpoint transaction.
#[derive(Debug, Clone)]
pub struct AgentReopenGuard {
    pub sandbox: SandboxMutationGuard,
    pub agent_fence: u64,
    pub native_conversation_id: String,
    pub runtime_generation: u64,
    pub owner_restart: Option<OwnerRestartOutputFence>,
}

#[derive(Debug, Clone)]
pub struct OwnerRestartOutputFence {
    pub agent_id: crate::AgentId,
    pub restart_operation: String,
    pub open_operation: String,
    pub open_request_sha256: String,
    pub lease: ActiveOpLease,
}

impl AgentReopenGuard {
    pub fn project(&self, agent: &Agent) -> Result<Agent, SandboxStoreError> {
        let exact_work = match &self.owner_restart {
            Some(restart) => {
                agent.id == restart.agent_id
                    && agent.status == AgentStatus::Restarting
                    && agent.operation_lease() == Some(&restart.lease)
                    && restart.lease.op_kind == MajorOpKind::RestartAgent
                    && restart.lease.phase == OpExecPhase::Executing
                    && restart.restart_operation == restart.lease.op_id
                    && restart.open_operation
                        == restart
                            .lease
                            .effect_keys(agent.id.as_str())
                            .supervisor_operation_key("restart_agent")
                            .as_str()
                    && restart.open_request_sha256.len() == 64
                    && restart
                        .open_request_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                    && agent
                        .conversation
                        .runtime_generation
                        .and_then(|prior| prior.checked_add(1))
                        == Some(self.runtime_generation)
            }
            None => agent.status == AgentStatus::Paused && agent.operation_lease().is_none(),
        };
        if agent.sandbox_id != self.sandbox.sandbox_id
            || agent.owner != self.sandbox.owner
            || !exact_work
            || agent.operation_fence() != self.agent_fence
            || agent.requested_stop_reason.is_some()
            || agent.conversation.active_turn.is_some()
            || agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|op| op.blocks_dispatch())
            || agent.conversation.conversation_id.as_deref() != Some(&self.native_conversation_id)
            || agent
                .conversation
                .runtime_generation
                .is_none_or(|old| old >= self.runtime_generation)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut projected = agent.clone();
        projected.conversation.runtime_generation = Some(self.runtime_generation);
        Ok(projected)
    }

    pub fn validate(
        &self,
        parent: &Sandbox,
        agent: &Agent,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.project(agent)?;
        let now_ms = seconds_from_rfc3339(at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or(SandboxStoreError::Conflict)?;
        if let Some(restart) = &self.owner_restart {
            return if self.sandbox.matches(parent)
                && parent.status == SandboxStatus::Active
                && now_ms < restart.lease.lease_until_ms
                && now_ms < restart.lease.deadline_at_ms
            {
                Ok(())
            } else {
                Err(SandboxStoreError::Conflict)
            };
        }
        let lease = parent
            .operation_lease()
            .ok_or(SandboxStoreError::Conflict)?;
        let target_generation = parent
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation)
            .or_else(|| {
                (parent.status == SandboxStatus::Reviving
                    && lease.op_kind == MajorOpKind::ReviveSandbox)
                    .then(|| {
                        parent
                            .lifecycle
                            .runtime_provision
                            .as_ref()
                            .filter(|reservation| reservation.operation_id == lease.op_id)
                            .map(|reservation| reservation.generation)
                    })
                    .flatten()
            });
        if !self.sandbox.matches(parent)
            || lease.phase != OpExecPhase::Executing
            || now_ms >= lease.lease_until_ms
            || now_ms >= lease.deadline_at_ms
            || !matches!(
                (parent.status, lease.op_kind),
                (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox)
                    | (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage)
            )
            || target_generation != Some(self.runtime_generation)
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}
