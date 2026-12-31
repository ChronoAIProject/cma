use cma_types::{SubjectId, WorktreeId};

use crate::agent::Agent;
use crate::lease::{ActiveOpLease, MajorOpKind};
use crate::status::WorktreeStatus;
use crate::typed_failure::TypedFailure;
use crate::SandboxModelError;

pub fn recovery_startup_id(agent: &Agent, requester: &SubjectId, operation_id: &str) -> String {
    cma_types::operation_keys::DeterministicKeyTree::ingress_scope_key(
        requester.as_str(),
        "recover_agent_worktree",
        &format!("{}:{operation_id}", agent.id),
    )
}

pub fn valid_operation(value: &str) -> bool {
    crate::binding::validation::valid_id(value, 1)
}

pub fn is_indeterminate_checkout(failure: &TypedFailure) -> bool {
    failure.class == "agent_runtime_rejected"
        && failure
            .detail
            .starts_with("runtime_mutation_outcome_unknown: ")
        || is_numbered_checkout_failure(failure)
}

pub fn is_numbered_checkout_failure(failure: &TypedFailure) -> bool {
    failure.class == "agent_runtime_rejected"
        && failure
            .detail
            .starts_with("agent_worktree_checkout_retained: ")
}

impl Agent {
    /// Creation provenance and the initial log forever describe the original worktree.
    // formal: core — Read the exact first retained Worktree or the current Worktree when no recovery exists. | worktree_recovery_records::creation_worktree_from_recoveries
    pub fn creation_worktree_id(&self) -> &WorktreeId {
        crate::worktree_recovery_records::creation_worktree_from_recoveries(
            &self.worktree_id,
            &self.work.worktree_recoveries,
        )
    }

    /// Match the numbered startup admitted for the most recent replacement Worktree.
    pub fn is_worktree_recovery_startup(&self, lease: &ActiveOpLease) -> bool {
        lease.op_kind == MajorOpKind::StartAgent
            && self.matches_worktree_recovery_startup(&lease.op_id, lease.originating_fence())
    }

    /// Match the latest replacement after the startup lease has settled.
    pub fn matches_worktree_recovery_startup(&self, operation: &str, fence: u64) -> bool {
        self.work.worktree_recoveries.last().is_some_and(|attempt| {
            self.worktree_id == attempt.successor_worktree_id
                && fence > attempt.original_next_fence
                && operation
                    == recovery_startup_id(self, &attempt.requested_by, &attempt.operation_id)
        })
    }

    pub fn validate_worktree_recoveries(&self) -> Result<(), SandboxModelError> {
        let attempts = &self.work.worktree_recoveries;
        if attempts.len() > 64 {
            return Err(SandboxModelError::invalid_value(
                "agent.work.worktree_recoveries",
            ));
        }
        for (index, attempt) in attempts.iter().enumerate() {
            let original = &attempt.original_worktree;
            let valid = valid_operation(&attempt.operation_id)
                && cma_types::seconds_from_rfc3339(&attempt.admitted_at).is_some()
                && !attempt.requested_by.as_str().is_empty()
                && original.workspace_id == self.workspace_id
                && original.sandbox_id == self.sandbox_id
                && original.owner == self.owner
                && original.agent_id.as_ref() == Some(&self.id)
                && original.status == WorktreeStatus::Failed
                && original.revision > 0
                && original.branch == format!("cma/{}", original.name)
                && !original.base_commit.is_empty()
                && original
                    .name
                    .strip_prefix("wt-")
                    .and_then(|v| v.parse::<u64>().ok())
                    .is_some_and(|v| v > 0)
                && is_indeterminate_checkout(&attempt.original_failure)
                && attempt
                    .original_cleanup_debt
                    .matches_recorded_worktree(original)
                && attempt.original_agent_revision > 0
                && attempt.original_agent_revision < self.revision
                && attempt.original_log_sequence <= self.conversation.last_seq
                && attempt.original_next_fence > 0
                && attempt.original_next_fence < self.work.next_fence
                && attempt.successor_worktree_id != original.id
                && attempts[..index].iter().all(|previous| {
                    previous.operation_id != attempt.operation_id
                        && previous.original_worktree.id != original.id
                        && previous.original_worktree.id != attempt.successor_worktree_id
                })
                && (index == 0 || attempts[index - 1].successor_worktree_id == original.id)
                && (index + 1 != attempts.len()
                    || attempt.successor_worktree_id == self.worktree_id);
            if !valid {
                return Err(SandboxModelError::invalid_value(
                    "agent.work.worktree_recoveries",
                ));
            }
        }
        Ok(())
    }
}
