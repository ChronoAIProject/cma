//! Exact retained connection identity before and after provider acknowledgement.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("prepared_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedAttachmentFrame<'a> {
    pub version: i64,
    pub runtime: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub conversation: &'a str,
    pub conversation_generation: u64,
    pub stream: Option<u128>,
}

/// Rule — Provider acknowledgement cannot substitute another stored attachment.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures prepared_attachment_unchanged_rule(before, after, same)))]
pub fn prepared_attachment_unchanged(
    before: &PreparedAttachmentFrame<'_>,
    after: &PreparedAttachmentFrame<'_>,
) -> bool {
    before.version == after.version
        && before.runtime == after.runtime
        && before.generation == after.generation
        && before.boot == after.boot
        && before.operation == after.operation
        && before.fence == after.fence
        && before.conversation == after.conversation
        && before.conversation_generation == after.conversation_generation
        && match (before.stream, after.stream) {
            (None, None) => true,
            (Some(before), Some(after)) => before == after,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedWorktreeFrame<'a> {
    pub id: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
    pub status: cma_sandbox_domain::status::WorktreeStatus,
    pub agent: Option<&'a str>,
    pub revision: u64,
}

/// Rule — Keep every field of the Worktree read before the provider effect.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures prepared_worktree_unchanged_rule(before, after, same)))]
pub fn prepared_worktree_unchanged(
    before: &PreparedWorktreeFrame<'_>,
    after: &PreparedWorktreeFrame<'_>,
) -> bool {
    before.id == after.id
        && before.workspace == after.workspace
        && before.sandbox == after.sandbox
        && before.owner == after.owner
        && before.name == after.name
        && before.path == after.path
        && before.branch == after.branch
        && before.base_commit == after.base_commit
        && matches!(
            (before.status, after.status),
            (
                cma_sandbox_domain::status::WorktreeStatus::Creating,
                cma_sandbox_domain::status::WorktreeStatus::Creating
            ) | (
                cma_sandbox_domain::status::WorktreeStatus::Ready,
                cma_sandbox_domain::status::WorktreeStatus::Ready
            ) | (
                cma_sandbox_domain::status::WorktreeStatus::Failed,
                cma_sandbox_domain::status::WorktreeStatus::Failed
            ) | (
                cma_sandbox_domain::status::WorktreeStatus::Removing,
                cma_sandbox_domain::status::WorktreeStatus::Removing
            ) | (
                cma_sandbox_domain::status::WorktreeStatus::Removed,
                cma_sandbox_domain::status::WorktreeStatus::Removed
            )
        )
        && before.revision == after.revision
        && match (before.agent, after.agent) {
            (None, None) => true,
            (Some(before), Some(after)) => before == after,
            _ => false,
        }
}

/// Rule — The post-reconnect Store snapshot must retain both the original
/// attachment and the original Worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures prepared_readback_rule(attachment, worktree, same)))]
pub fn prepared_readback_unchanged(
    attachment: (&PreparedAttachmentFrame<'_>, &PreparedAttachmentFrame<'_>),
    worktree: (&PreparedWorktreeFrame<'_>, &PreparedWorktreeFrame<'_>),
) -> bool {
    prepared_attachment_unchanged(attachment.0, attachment.1)
        && prepared_worktree_unchanged(worktree.0, worktree.1)
}
