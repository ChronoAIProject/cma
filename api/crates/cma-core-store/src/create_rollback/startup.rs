//! Qualify the exact Agent reservation before constructing its failed state.

use super::CreateStartup;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    AgentOrigin, AgentStatus, Sandbox, SandboxOrigin, SandboxStoreError, TypedFailure,
};
use layer2_core::SubjectId;

// Admission can happen on a member that does not own the parent's shard.
// An initial claim fills this vacancy under fence 1. A takeover after an
// actual dispatch must advance the fence.
pub const STARTUP_UNCLAIMED: &str = "unclaimed";

pub fn startup_operation_id(origin: &AgentOrigin, owner: &SubjectId, creation_key: &str) -> String {
    match origin {
        AgentOrigin::Lifecycle { operation_id } => operation_id.clone(),
        _ => layer2_core::DeterministicKeyTree::ingress_scope_key(
            owner.as_str(),
            "start_agent",
            creation_key,
        ),
    }
}

pub fn matches_prepared_agent(agent: &layer2_core::sandbox::Agent, lease: &ActiveOpLease) -> bool {
    lease.op_id == startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key)
        && lease.op_kind == MajorOpKind::StartAgent
        && lease.op_fence == 1
        && lease.originating_fence() == 1
        && lease.phase == OpExecPhase::Executing
}

impl CreateStartup {
    // formal: open — Qualify the exact starting Agent and build its failure without changing the original child settlement order. | create_rollback::failed_child_retains_startup_lineage
    pub fn failed_child(
        &self,
        parent: &Sandbox,
        failure: &TypedFailure,
        at: &str,
    ) -> Result<layer2_core::sandbox::Agent, SandboxStoreError> {
        let agent = &self.agent;
        if agent.sandbox_id != parent.id
            || agent.owner != parent.owner
            || !matches!((&parent.origin, &agent.origin),
                (SandboxOrigin::Lifecycle { operation_id: parent },
                    AgentOrigin::Lifecycle { operation_id: agent }) if parent == agent)
            || agent.status != AgentStatus::Starting
            || !matches_prepared_agent(agent, &self.lease)
            || self
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.envelope.agent_id != agent.id)
            || (self.receipt.is_none() && self.hold.is_some())
        {
            return Err(SandboxStoreError::Conflict);
        }
        let corrupt = |error: layer2_core::sandbox::SandboxModelError| {
            SandboxStoreError::Corrupt(error.to_string())
        };
        let mut failed = agent.clone();
        let mut reason = failure.clone();
        if parent
            .operation_lease()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
        {
            if self.lease.owner_member != STARTUP_UNCLAIMED || !agent.has_no_runtime_effects() {
                return Err(SandboxStoreError::Conflict);
            }
            reason.class = "agent_parent_failed".into();
        }
        if let Some(first) = &mut failed.conversation.first_message {
            first.fail_startup(at.into()).map_err(corrupt)?;
        }
        failed.work.settle(at.into());
        failed.fail(reason, at.into()).map_err(corrupt)?;
        failed.conversation.last_seq = failed
            .conversation
            .last_seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        Ok(failed)
    }
}
