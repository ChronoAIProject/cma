use layer2_core::sandbox::store::{
    AgentSkillResultGuard, AgentWorkPublicationLineage, AgentWorkPublicationParents,
    SandboxStoreError,
};
use layer2_core::sandbox::work_retry::WorkRetryFailure;
#[cfg(test)]
use layer2_core::sandbox::TypedFailure;
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, Workspace, Worktree, WorktreeStatus};
use layer3_adapter::{AdapterError, RuntimeHandle};

use super::super::agent_skills::AgentSkillResolutionError;
use super::AgentWorker;

mod context;
pub(in crate::sandbox) mod effects;
mod failures;
pub(in crate::sandbox) mod lifecycle_failure;
pub(super) use failures::{adapter_failure, cleanup_failure, skill_failure};
use failures::{missing_parent, parent_store_failure};
#[cfg(test)]
mod ledger_hold_tests;
mod mapping;
mod publication;
pub(super) use publication::PublicationParents;
mod retry_delay;
#[cfg(test)]
mod startup_hold_tests;
pub(super) use crate::sandbox::runtime_mapping::runtime_capabilities;
pub(super) use crate::sandbox::runtime_mapping::runtime_options;
pub(super) use mapping::{validate_runtime_skills, validate_skills};

pub(super) struct AgentContext {
    pub(super) sandbox: Sandbox,
    pub(super) workspace: Workspace,
    pub(super) worktree: Worktree,
    pub(super) runtime: RuntimeHandle,
    #[cfg(test)]
    pub(super) agent_resource_preparation: bool,
}

impl AgentContext {
    pub(super) fn publication_parents(&self) -> AgentWorkPublicationParents {
        AgentWorkPublicationParents {
            sandbox_revision: self.sandbox.revision,
            workspace_revision: self.workspace.revision,
            worktree_revision: self.worktree.revision,
            lineage: AgentWorkPublicationLineage::Authorized,
        }
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{class}: {detail}")]
pub(in crate::sandbox) struct WorkerFailure {
    class: &'static str,
    detail: String,
    retryable: bool,
    retry_kind: WorkRetryFailure,
}

impl WorkerFailure {
    pub(in crate::sandbox) fn retryable(class: &'static str, detail: impl Into<String>) -> Self {
        Self {
            class,
            detail: detail.into(),
            retryable: true,
            retry_kind: if class == "agent_parent_not_ready" {
                WorkRetryFailure::Waiting
            } else {
                WorkRetryFailure::Transient
            },
        }
    }

    pub(super) fn terminal(class: &'static str, detail: impl Into<String>) -> Self {
        Self {
            class,
            detail: detail.into(),
            retryable: false,
            retry_kind: WorkRetryFailure::ExternalAction,
        }
    }

    pub(in crate::sandbox::agent_worker) fn is_ledger_hold(&self) -> bool {
        self.class == layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD
    }

    pub(in crate::sandbox::agent_worker) fn is_startup_hold(&self) -> bool {
        self.class == layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD
    }

    pub(in crate::sandbox::agent_worker) fn is_runtime_hold(&self) -> bool {
        self.is_ledger_hold() || self.is_startup_hold()
    }

    #[cfg(test)]
    fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: bounded(&self.detail, 4 * 1024),
        }
    }

    pub(in crate::sandbox::agent_worker) fn class(&self) -> &'static str {
        self.class
    }

    pub(in crate::sandbox::agent_worker) fn is_retryable(&self) -> bool {
        self.retryable
    }
}

pub(super) fn claimed_fence(agent: &Agent, holder: &str) -> Result<u64, SandboxStoreError> {
    agent
        .operation_lease()
        .filter(|lease| lease.owner_member == holder)
        .map(|lease| lease.op_fence)
        .ok_or(SandboxStoreError::Conflict)
}

pub(super) fn bump_log_sequence(agent: &mut Agent, count: usize) -> Result<(), SandboxStoreError> {
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(u64::try_from(count).map_err(|_| SandboxStoreError::SequenceConflict)?)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    Ok(())
}

pub(super) fn validate_lineage(
    agent: &Agent,
    sandbox: &Sandbox,
    workspace: &Workspace,
    worktree: &Worktree,
) -> Result<(), WorkerFailure> {
    let valid = sandbox.id == agent.sandbox_id
        && sandbox.owner == agent.owner
        && workspace.id == agent.workspace_id
        && workspace.sandbox_id == sandbox.id
        && workspace.owner == agent.owner
        && worktree.id == agent.worktree_id
        && worktree.workspace_id == workspace.id
        && worktree.sandbox_id == sandbox.id
        && worktree.owner == agent.owner
        && worktree.agent_id.as_ref() == Some(&agent.id)
        && worktree.path == format!("{}/.worktrees/{}", workspace.path, worktree.name)
        && AgentSkillResultGuard::matches_worktree_branch(&worktree.name, &worktree.branch)
        && (workspace.resolved_commit.as_ref() == Some(&worktree.base_commit)
            || (worktree.base_commit.is_empty()
                && agent.has_no_runtime_effects()
                && matches!((&agent.origin, &sandbox.origin),
                    (layer2_core::sandbox::AgentOrigin::Lifecycle { operation_id: a },
                    layer2_core::sandbox::SandboxOrigin::Lifecycle { operation_id: s }) if a == s)));
    if valid {
        Ok(())
    } else {
        Err(WorkerFailure::terminal(
            "agent_lineage_invalid",
            "agent parent records do not describe the same runtime resources",
        ))
    }
}

#[cfg(test)]
fn bounded(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_owned();
    }
    let mut end = limit;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
