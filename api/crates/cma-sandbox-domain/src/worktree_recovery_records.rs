#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worktree_recovery_records_spec.rs");

use crate::agent_work::{AgentCleanupDebt, AgentEffect};
use crate::typed_failure::TypedFailure;
use crate::worktree::Worktree;
use crate::worktree_recovery_identity::{
    recorded_worktree_workspace, worktree_add_digest_inputs, worktree_add_identity_matches,
};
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

    // formal: core — Compare the exact retained operation and the digest of its original request. | worktree_recovery_identity::worktree_add_identity_matches
    pub fn matches(&self, worktree: &Worktree, workspace_name: &str) -> bool {
        worktree_add_identity_matches(
            &self.operation_id,
            workspace_name,
            &worktree.name,
            &self.request_sha256,
            || worktree_add_digest(workspace_name, worktree),
        )
    }

    // formal: core — Use the original recorded workspace component to check the retained request. | worktree_recovery_identity::recorded_worktree_workspace
    pub fn matches_recorded_worktree(&self, worktree: &Worktree) -> bool {
        let Some(workspace) =
            recorded_worktree_workspace(worktree.path.as_bytes(), worktree.name.as_bytes())
        else {
            return false;
        };
        std::str::from_utf8(workspace).is_ok_and(|name| self.matches(worktree, name))
    }
}

// formal: core — Feed the exact domain tag and three framed fields to the existing SHA-256 library. | worktree_recovery_identity::worktree_add_digest_inputs
pub fn worktree_add_digest(workspace_name: &str, worktree: &Worktree) -> String {
    let (tag, fields) =
        worktree_add_digest_inputs(workspace_name, &worktree.name, &worktree.base_commit);
    let mut digest = Sha256::new();
    digest.update(tag);
    for (length, field) in fields {
        digest.update(length);
        digest.update(field);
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
