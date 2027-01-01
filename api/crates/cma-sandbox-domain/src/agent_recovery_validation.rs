use cma_types::{SubjectId, WorktreeId};

use crate::agent::checkout::{checkout_is_retained, checkout_outcome_is_open};
use crate::agent::recovery::{
    is_recovery_lease, is_recovery_startup, recoveries_are_linked, recovery_is_kept,
    FailedWorktree, RecoveryCounters, RecoveryEvidence, RecoveryLink, RecoveryStartup,
    WorktreeOwner, MAX_WORKTREE_RECOVERIES,
};
use crate::agent::Agent;
use crate::lease::ActiveOpLease;
use crate::typed_failure::TypedFailure;
use crate::worktree::naming::{has_worktree_number, is_worktree_branch};
use crate::worktree_recovery_records::AgentWorktreeRecovery;
use crate::SandboxModelError;

// formal: no decision — Derive the startup key from the requester, the Agent and the recovery operation.
pub fn recovery_startup_id(agent: &Agent, requester: &SubjectId, operation_id: &str) -> String {
    cma_types::operation_keys::DeterministicKeyTree::ingress_scope_key(
        requester.as_str(),
        "recover_agent_worktree",
        &format!("{}:{operation_id}", agent.id),
    )
}

// formal: core — Check the operation as a binding identifier. | binding::validation::valid_id
pub fn valid_operation(value: &str) -> bool {
    crate::binding::validation::valid_id(value, 1)
}

// formal: core — Pass the class and the detail of the failure. | agent::checkout::checkout_outcome_is_open
pub fn is_indeterminate_checkout(failure: &TypedFailure) -> bool {
    checkout_outcome_is_open(&failure.class, &failure.detail)
}

// formal: core — Pass the class and the detail of the failure. | agent::checkout::checkout_is_retained
pub fn is_numbered_checkout_failure(failure: &TypedFailure) -> bool {
    checkout_is_retained(&failure.class, &failure.detail)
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
    // formal: core — Pass the kind, the first fence and the operation of the lease. | agent::recovery::is_recovery_lease
    pub fn is_worktree_recovery_startup(&self, lease: &ActiveOpLease) -> bool {
        let last = self.last_recovery_operation();
        is_recovery_lease(
            lease.op_kind,
            self.recovery_startup(last.as_deref()),
            lease.originating_fence(),
            &lease.op_id,
        )
    }

    /// Match the latest replacement after the startup lease has settled.
    // formal: core — Compare the startup with the one that the last recovery derives. | agent::recovery::is_recovery_startup
    pub fn matches_worktree_recovery_startup(&self, operation: &str, fence: u64) -> bool {
        let last = self.last_recovery_operation();
        is_recovery_startup(self.recovery_startup(last.as_deref()), fence, operation)
    }

    // formal: no decision — Derive the startup key of the last recovery, if there is one.
    fn last_recovery_operation(&self) -> Option<String> {
        let last = self.work.worktree_recoveries.last()?;
        Some(recovery_startup_id(
            self,
            &last.requested_by,
            &last.operation_id,
        ))
    }

    // formal: no decision — Borrow the last recovery together with its startup key.
    fn recovery_startup<'a>(&'a self, operation: Option<&'a str>) -> Option<RecoveryStartup<'a>> {
        let last = self.work.worktree_recoveries.last()?;
        Some(RecoveryStartup {
            operation: operation?,
            successor: last.successor_worktree_id.as_str(),
            current: self.worktree_id.as_str(),
            admitted_fence: last.original_next_fence,
        })
    }

    // formal: core — Pass every recovery with the result of its own evidence, and at most one above the limit. | agent::recovery::recoveries_are_linked
    pub fn validate_worktree_recoveries(&self) -> Result<(), SandboxModelError> {
        let recoveries = self.work.worktree_recoveries.iter();
        let links: Vec<_> = recoveries
            .take(MAX_WORKTREE_RECOVERIES + 1)
            .map(|attempt| RecoveryLink {
                kept: self.keeps_recovery(attempt),
                operation: &attempt.operation_id,
                original: attempt.original_worktree.id.as_str(),
                successor: attempt.successor_worktree_id.as_str(),
            })
            .collect();
        if !recoveries_are_linked(&links, self.worktree_id.as_str()) {
            return Err(SandboxModelError::invalid_value(
                "agent.work.worktree_recoveries",
            ));
        }
        Ok(())
    }

    // formal: core — Pass the kept Worktree, both sets of counters and the results of the evidence. | agent::recovery::recovery_is_kept
    fn keeps_recovery(&self, attempt: &AgentWorktreeRecovery) -> bool {
        let original = &attempt.original_worktree;
        recovery_is_kept(
            WorktreeOwner {
                agent: self.id.as_str(),
                workspace: self.workspace_id.as_str(),
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
            },
            RecoveryCounters {
                revision: self.revision,
                log_sequence: self.conversation.last_seq,
                next_fence: self.work.next_fence,
            },
            RecoveryCounters {
                revision: attempt.original_agent_revision,
                log_sequence: attempt.original_log_sequence,
                next_fence: attempt.original_next_fence,
            },
            FailedWorktree {
                agent: original.agent_id.as_ref().map(|agent| agent.as_str()),
                workspace: original.workspace_id.as_str(),
                sandbox: original.sandbox_id.as_str(),
                owner: original.owner.as_str(),
                status: original.status,
                revision: original.revision,
                base_commit: &original.base_commit,
            },
            RecoveryEvidence {
                requester: attempt.requested_by.as_str(),
                admitted_at: cma_types::seconds_from_rfc3339(&attempt.admitted_at),
                operation: valid_operation(&attempt.operation_id),
                name: has_worktree_number(&original.name),
                branch: is_worktree_branch(&original.branch, &original.name),
                open_outcome: is_indeterminate_checkout(&attempt.original_failure),
                cleanup_debt: attempt
                    .original_cleanup_debt
                    .matches_recorded_worktree(original),
            },
        )
    }
}
