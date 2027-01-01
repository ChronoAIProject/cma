use cma_conversation_domain::reopen_guard::{
    reopen_agent_allowed, reopen_parent_allowed, ReopenAgent, ReopenAuthority, ReopenDelivery,
    ReopenExpiry, ReopenLease, ReopenParent, ReopenReservation, ReopenRestart,
};

use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::{Agent, AgentOperationDelivery, Sandbox};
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
        let open_operation = self.owner_restart.as_ref().map(|restart| {
            restart
                .lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("restart_agent")
        });
        let restart = self
            .owner_restart
            .as_ref()
            .zip(open_operation.as_ref())
            .map(|(restart, open_operation)| ReopenRestart {
                agent: restart.agent_id.as_str(),
                lease_held: agent.operation_lease() == Some(&restart.lease),
                kind: restart.lease.op_kind,
                phase: restart.lease.phase,
                operation: &restart.restart_operation,
                lease_operation: &restart.lease.op_id,
                open_operation: &restart.open_operation,
                lease_open_operation: open_operation.as_str(),
                request_sha256: &restart.open_request_sha256,
            });
        let authority = ReopenAuthority {
            sandbox: self.sandbox.sandbox_id.as_str(),
            owner: self.sandbox.owner.as_str(),
            operation_fence: self.agent_fence,
            conversation: &self.native_conversation_id,
            generation: self.runtime_generation,
            restart,
        };
        if !reopen_agent_allowed(reopened_agent(agent), authority) {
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
        let restart = self.owner_restart.as_ref().map(|restart| ReopenExpiry {
            lease_until_ms: restart.lease.lease_until_ms,
            deadline_at_ms: restart.lease.deadline_at_ms,
        });
        let unchanged = self.sandbox.matches(parent);
        if reopen_parent_allowed(
            reopen_parent(parent, unchanged),
            restart,
            self.runtime_generation,
            now_ms,
        ) {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }
}

fn reopened_agent(agent: &Agent) -> ReopenAgent<'_> {
    ReopenAgent {
        id: agent.id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
        status: agent.status,
        leased: agent.operation_lease().is_some(),
        operation_fence: agent.operation_fence(),
        stop_requested: agent.requested_stop_reason.is_some(),
        active_turn: agent.conversation.active_turn,
        delivery: agent
            .conversation
            .operation
            .as_ref()
            .map(|operation| reopen_delivery(operation.state)),
        conversation: agent.conversation.conversation_id.as_deref(),
        generation: agent.conversation.runtime_generation,
    }
}

/// Name the stored delivery state one to one. The rule decides which states refuse.
fn reopen_delivery(state: AgentOperationDelivery) -> ReopenDelivery {
    match state {
        AgentOperationDelivery::DispatchFenced => ReopenDelivery::DispatchFenced,
        AgentOperationDelivery::WriteConfirmed => ReopenDelivery::WriteConfirmed,
        AgentOperationDelivery::ExecutionObserved => ReopenDelivery::ExecutionObserved,
        AgentOperationDelivery::PreWriteFailed => ReopenDelivery::PreWriteFailed,
        AgentOperationDelivery::RecoveryRequired => ReopenDelivery::RecoveryRequired,
        AgentOperationDelivery::RuntimeLost => ReopenDelivery::RuntimeLost,
    }
}

fn reopen_parent(parent: &Sandbox, unchanged: bool) -> ReopenParent<'_> {
    ReopenParent {
        unchanged,
        status: parent.status,
        lease: parent.operation_lease().map(|lease| ReopenLease {
            operation: &lease.op_id,
            kind: lease.op_kind,
            phase: lease.phase,
            lease_until_ms: lease.lease_until_ms,
            deadline_at_ms: lease.deadline_at_ms,
        }),
        runtime_generation: parent
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
        reservation: parent
            .lifecycle
            .runtime_provision
            .as_ref()
            .map(|reservation| ReopenReservation {
                operation: &reservation.operation_id,
                generation: reservation.generation,
            }),
    }
}
