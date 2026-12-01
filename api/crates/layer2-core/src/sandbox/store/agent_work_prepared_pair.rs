//! The one permitted paired startup publication. Native preparation ownership
//! must still be proved and write-fenced by the store in the publication transaction.
use crate::sandbox::{Agent, AgentOrigin, AgentStatus};

use super::AgentWorkMutation;

impl AgentWorkMutation {
    /// Verify the single runtime mutation that prepared both the Worktree and
    /// Agent home. The store must separately fence the consumed preparation
    /// and the parents in the same publication transaction.
    pub fn validate_prepared_resources(
        &self,
        context: &super::PreparedAgentOpenContext,
        current: &Agent,
        request: &layer3_adapter::wire::v4::PrepareAgentResourcesRequest,
        response: &layer3_adapter::wire::v4::PrepareAgentResourcesResponse,
    ) -> Result<(), super::SandboxStoreError> {
        use super::SandboxStoreError;
        use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        use crate::sandbox::{SandboxStatus, WorkspaceStatus, WorktreeStatus};

        let lease = current
            .operation_lease()
            .filter(|lease| {
                lease.op_kind == MajorOpKind::StartAgent
                    && lease.phase == OpExecPhase::Executing
                    && lease.op_fence == self.fence
                    && lease.op_fence == current.operation_fence()
                    && lease.owner_member == self.holder
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let at = super::agent_work_validation::stamp(&self.appended_at)?;
        let at_ms = i64::try_from(at)
            .ok()
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or(SandboxStoreError::Conflict)?;
        let witness = request
            .provenance
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let sandbox = &context.sandbox;
        let workspace = &context.workspace;
        let tree = &context.worktree;
        let runtime = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|home| home.identity().ok())
            .ok_or(SandboxStoreError::Conflict)?;
        let key = lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("prepare_agent_resources");
        let plan = &request.request;
        let receipt = &response.receipt;
        let resources = &receipt.resources;
        if current.status != AgentStatus::Starting
            || !matches!(current.origin, AgentOrigin::Lifecycle { .. })
            || current.requested_stop_reason.is_some()
            || current.work.original_open.is_some()
            || !current.work.cleanup_debt.is_empty()
            || !current.work.live_skills.is_empty()
            || current.work.resolved_skills.as_deref() != Some(&[])
            || !current.profile.content.skills.is_empty()
            || current.conversation.conversation_id.is_some()
            || current.conversation.runtime_generation.is_some()
            || current.revision != self.expected_agent_revision
            || super::agent_work_validation::stamp(&current.updated_at)? > at
            || at_ms >= lease.lease_until_ms
            || at_ms >= lease.deadline_at_ms
            || sandbox.id != current.sandbox_id
            || sandbox.owner != current.owner
            || sandbox.status != SandboxStatus::Active
            || !sandbox.credential.delivered
            || workspace.id != current.workspace_id
            || workspace.owner != current.owner
            || workspace.sandbox_id != sandbox.id
            || workspace.status != WorkspaceStatus::Ready
            || tree.id != current.worktree_id
            || tree.owner != current.owner
            || tree.sandbox_id != sandbox.id
            || tree.workspace_id != workspace.id
            || tree.agent_id.as_ref() != Some(&current.id)
            || tree.status != WorktreeStatus::Creating
            || witness.runtime.sandbox_id != sandbox.id.as_str()
            || witness.runtime.home_identity != home
            || runtime.provision_generation != Some(witness.runtime.generation)
            || runtime.boot_id.as_deref() != Some(witness.runtime.boot_id.as_str())
            || witness.workspace_id.as_deref() != Some(workspace.id.as_str())
            || witness.originating_fence != lease.originating_fence()
            || request.authority_fence != lease.op_fence
            || response.authority_fence != lease.op_fence
            || plan.rt_op_id != key.as_str()
            || receipt.rt_op_id != plan.rt_op_id
            || resources.agent_id.as_str() != current.id.as_str()
            || plan.resources.agent_id != resources.agent_id
            || plan.resources.worktree.workspace != workspace.name
            || plan.resources.worktree.name != tree.name
            || plan.resources.base != tree.base_commit
            || workspace.resolved_commit.as_ref() != Some(&tree.base_commit)
            || resources.worktree_path != tree.path
            || resources.branch != tree.branch
            || resources.base_commit != tree.base_commit
            || receipt.conversation_id != plan.conversation_id
            || current.work.warm_conversation_id.as_deref()
                != Some(receipt.conversation_id.0.as_ref())
            || receipt.output_stream_id.is_nil()
            || self.worktree.is_some()
            || self.sandbox_event.is_some()
            || !self.agent_logs.is_empty()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut expected = current.clone();
        expected.revision = expected
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        expected.updated_at.clone_from(&self.appended_at);
        if self.agent != expected {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

/// Identify the eventless prepared-resource publication, whose caller must
/// independently authenticate the paired runtime receipt.
pub fn is_prepared_agent_replay_pair(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    let mut expected = current.clone();
    let Some(revision) = current.revision.checked_add(1) else {
        return false;
    };
    expected.revision = revision;
    expected.updated_at.clone_from(&mutation.appended_at);
    current.status == AgentStatus::Starting
        && matches!(current.origin, AgentOrigin::Lifecycle { .. })
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == current.operation_fence()
                && lease.op_fence == mutation.fence
                && lease.owner_member == mutation.holder
        })
        && current.work.warm_conversation_id.is_some()
        && current.work.resolved_skills.as_deref() == Some(&[])
        && current.profile.content.skills.is_empty()
        && current.work.original_open.is_none()
        && current.work.cleanup_debt.is_empty()
        && current.conversation.conversation_id.is_none()
        && current.conversation.runtime_generation.is_none()
        && mutation.expected_agent_revision == current.revision
        && mutation.agent == expected
        && mutation.worktree.is_none()
        && mutation.sandbox_event.is_none()
        && mutation.agent_logs.is_empty()
}
