use layer2_core::sandbox::store::{
    AgentSkillResultGuard, AgentWorkPublicationLineage, AgentWorkPublicationParents,
    SandboxStoreError,
};
use layer2_core::sandbox::work_retry::WorkRetryFailure;
#[cfg(test)]
use layer2_core::sandbox::TypedFailure;
use layer2_core::sandbox::{Agent, Sandbox, Workspace, Worktree};
use layer3_adapter::{AdapterError, RuntimeHandle};

use crate::agent_skills::AgentSkillResolutionError;

mod failures;
pub use failures::{
    adapter_failure, cleanup_failure, missing_parent, parent_store_failure, skill_failure,
};
#[cfg(test)]
mod ledger_hold_tests;
pub mod mapping;
pub mod retry_delay;
#[cfg(test)]
mod startup_hold_tests;
pub use mapping::{validate_runtime_skills, validate_skills};

/// Allocate a large child future before its async caller polls it. Boxing inside an async
/// caller still reserves the child's construction temporary on that caller's stack.
// formal: blocked — Box allocation and dynamic future coercion preserve child construction before polling | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn constructed<'a, F, Fut>(
    construct: F,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Fut::Output> + Send + 'a>>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future + Send + 'a,
{
    Box::pin(construct())
}

pub struct AgentContext {
    pub sandbox: Sandbox,
    pub workspace: Workspace,
    pub worktree: Worktree,
    pub runtime: RuntimeHandle,
    pub runtime_status: Option<layer3_adapter::RuntimeStatus>,
}

impl AgentContext {
    // formal: blocked — Project legacy parent revisions and authorized lineage marker | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn publication_parents(&self) -> AgentWorkPublicationParents {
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
pub struct WorkerFailure {
    class: &'static str,
    detail: String,
    retryable: bool,
    retry_kind: WorkRetryFailure,
}

impl WorkerFailure {
    // formal: blocked — Exact retry class selection and owned detail conversion | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn retryable(class: &'static str, detail: impl Into<String>) -> Self {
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

    // formal: blocked — Owned detail conversion and fixed terminal retry metadata | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn terminal(class: &'static str, detail: impl Into<String>) -> Self {
        Self {
            class,
            detail: detail.into(),
            retryable: false,
            retry_kind: WorkRetryFailure::ExternalAction,
        }
    }

    // formal: core — Project legacy failure class string to exact hold classifier | operation_rules::runtime_hold
    pub fn is_ledger_hold(&self) -> bool {
        crate::operation_rules::runtime_hold(self.class)
            == crate::operation_rules::RuntimeHold::Ledger
    }

    // formal: core — Project legacy failure class string to exact hold classifier | operation_rules::runtime_hold
    pub fn is_startup_hold(&self) -> bool {
        crate::operation_rules::runtime_hold(self.class)
            == crate::operation_rules::RuntimeHold::Startup
    }

    // formal: core — Combine exact startup and ledger hold qualification | operation_rules::runtime_hold
    pub fn is_runtime_hold(&self) -> bool {
        self.is_ledger_hold() || self.is_startup_hold()
    }

    #[cfg(test)]
    fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: bounded(&self.detail, 4 * 1024),
        }
    }

    // formal: no decision — Return stored retry classification
    pub fn retry_kind(&self) -> WorkRetryFailure {
        self.retry_kind
    }

    // formal: no decision — Return stored closed failure class
    pub fn class(&self) -> &'static str {
        self.class
    }

    // formal: no decision — Return stored retry permission
    pub fn is_retryable(&self) -> bool {
        self.retryable
    }
}

// formal: blocked — Legacy parent records, resource paths and exact commit/origin identity equality | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
pub fn validate_lineage(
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
