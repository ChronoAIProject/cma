use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use super::{AgentCleanupDebt, TypedFailure, Worktree};
use crate::{SubjectId, WorktreeId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorktreeAddFailureEvidence {
    #[serde(rename = "step")]
    action: WorktreeAddAction,
    pub operation_id: String,
    pub request_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum WorktreeAddAction {
    #[serde(rename = "add_worktree")]
    Add,
}

impl WorktreeAddFailureEvidence {
    pub(super) fn from_debt(debt: &AgentCleanupDebt) -> Option<Self> {
        let worktree =
            AgentCleanupDebt::worktree(debt.operation_id.clone(), debt.request_sha256.clone());
        (debt == &worktree).then_some(Self {
            action: WorktreeAddAction::Add,
            operation_id: debt.operation_id.clone(),
            request_sha256: debt.request_sha256.clone(),
        })
    }

    pub(super) fn matches(&self, worktree: &Worktree, workspace_name: &str) -> bool {
        let operation_id = format!("worktree:{workspace_name}:{}:add:v1", worktree.name);
        if self.operation_id != operation_id {
            return false;
        }
        self.request_sha256 == worktree_add_digest(workspace_name, worktree)
    }

    pub(super) fn matches_recorded_worktree(&self, worktree: &Worktree) -> bool {
        worktree
            .path
            .strip_prefix(super::workspace::SANDBOX_HOME)
            .and_then(|path| path.strip_suffix(&format!("/.worktrees/{}", worktree.name)))
            .is_some_and(|name| !name.is_empty() && self.matches(worktree, name))
    }
}

pub(super) fn worktree_add_digest(workspace_name: &str, worktree: &Worktree) -> String {
    // The recorded add receipt used length-prefixed UTF-8 fields in this order.
    let mut digest = Sha256::new();
    digest.update(b"chrono.worktree.add.v1\0");
    for field in [workspace_name, &worktree.name, &worktree.base_commit] {
        digest.update(u32::try_from(field.len()).unwrap_or(u32::MAX).to_be_bytes());
        digest.update(field.as_bytes());
    }
    format!("{:x}", digest.finalize())
}
