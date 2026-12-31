#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worktree_recovery_records_spec.rs");

use crate::agent_work::{AgentCleanupDebt, AgentEffect};
use crate::typed_failure::TypedFailure;
use crate::worktree::{Worktree, SANDBOX_HOME};
use cma_types::{SubjectId, WorktreeId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentWorktreeRecovery {
    pub operation_id: String,
    pub requested_by: SubjectId,
    pub admitted_at: String,
    pub original_worktree: Worktree,
    pub original_failure: TypedFailure,
    pub original_cleanup_debt: WorktreeAddFailureEvidence,
    pub original_agent_revision: u64,
    pub original_log_sequence: u64,
    pub original_next_fence: u64,
    pub successor_worktree_id: WorktreeId,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct WorktreeAddFailureEvidence {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "step"))]
    action: WorktreeAddAction,
    pub operation_id: String,
    pub request_sha256: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
enum WorktreeAddAction {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "add_worktree"))]
    Add,
}

/// Keep the original fields only for a retained AddWorktree cleanup debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_add_evidence_rule(debt, result)))]
pub fn retained_worktree_add_evidence(debt: &AgentCleanupDebt) -> Option<WorktreeAddFailureEvidence> {
    if !matches!(debt.effect, AgentEffect::AddWorktree) {
        return None;
    }
    Some(WorktreeAddFailureEvidence {
        action: WorktreeAddAction::Add,
        operation_id: debt.operation_id.clone(),
        request_sha256: debt.request_sha256.clone(),
    })
}

impl WorktreeAddFailureEvidence {
    // formal: core — Use the original cleanup debt and retain the exact evidence. | worktree_recovery_records::retained_worktree_add_evidence
    pub fn from_debt(debt: &AgentCleanupDebt) -> Option<Self> {
        retained_worktree_add_evidence(debt)
    }

    // formal: open — Prove the retained operation identity and request digest comparison.
    pub fn matches(&self, worktree: &Worktree, workspace_name: &str) -> bool {
        let operation_id = format!("worktree:{workspace_name}:{}:add:v1", worktree.name);
        if self.operation_id != operation_id {
            return false;
        }
        self.request_sha256 == worktree_add_digest(workspace_name, worktree)
    }

    // formal: open — Prove the recorded checkout path and exact retained identity comparison.
    pub fn matches_recorded_worktree(&self, worktree: &Worktree) -> bool {
        worktree
            .path
            .strip_prefix(SANDBOX_HOME)
            .and_then(|path| path.strip_suffix(&format!("/.worktrees/{}", worktree.name)))
            .is_some_and(|name| !name.is_empty() && self.matches(worktree, name))
    }
}

// formal: open — Prove the three ordered length-prefixed fields supplied to sha2::Sha256.
pub fn worktree_add_digest(workspace_name: &str, worktree: &Worktree) -> String {
    // The recorded add receipt used length-prefixed UTF-8 fields in this order.
    let mut digest = Sha256::new();
    digest.update(b"chrono.worktree.add.v1\0");
    for field in [workspace_name, &worktree.name, &worktree.base_commit] {
        digest.update(u32::try_from(field.len()).unwrap_or(u32::MAX).to_be_bytes());
        digest.update(field.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

/// Resolve the Worktree recorded by the Agent's original creation event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_worktree_rule(current, recoveries@, result)))]
pub fn creation_worktree_from_recoveries<'a>(
    current: &'a WorktreeId,
    recoveries: &'a [AgentWorktreeRecovery],
) -> &'a WorktreeId {
    if recoveries.is_empty() {
        current
    } else {
        &recoveries[0].original_worktree.id
    }
}
