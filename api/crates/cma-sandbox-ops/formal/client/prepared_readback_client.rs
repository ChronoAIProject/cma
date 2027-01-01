use vstd::prelude::*;

use cma_sandbox_domain::status::WorktreeStatus;
use cma_sandbox_ops::agent_worker::prepared_readback_rules::{
    prepared_attachment_unchanged, prepared_readback_unchanged, prepared_worktree_unchanged,
    PreparedAttachmentFrame,
    PreparedWorktreeFrame,
};

verus! {

pub fn check_prepared_attachment_unchanged_rule() {
    let original = PreparedAttachmentFrame {
        version: 1, runtime: "sandbox", generation: 7, boot: "boot", operation: "operation",
        fence: 4, conversation: "conversation", conversation_generation: 5, stream: Some(13),
    };
    let changed_stream = PreparedAttachmentFrame {
        version: 1, runtime: "sandbox", generation: 7, boot: "boot", operation: "operation",
        fence: 4, conversation: "conversation", conversation_generation: 5, stream: Some(14),
    };
    let absent_stream = PreparedAttachmentFrame {
        version: 1, runtime: "sandbox", generation: 7, boot: "boot", operation: "operation",
        fence: 4, conversation: "conversation", conversation_generation: 5, stream: None,
    };
    let equal = prepared_attachment_unchanged(&original, &original);
    let changed = prepared_attachment_unchanged(&original, &changed_stream);
    let absent = prepared_attachment_unchanged(&original, &absent_stream);
    assert(equal && !changed && !absent); // checks prepared_attachment_unchanged_rule with check_prepared_attachment_unchanged_rule in prepared_connection::prepared_readback_keeps_attachment_and_worktree_fields
}

pub fn check_prepared_worktree_unchanged_rule() {
    let original = PreparedWorktreeFrame {
        id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "tree",
        path: "home/tree", branch: "branch", base_commit: "commit", status: WorktreeStatus::Ready,
        agent: Some("agent"), revision: 7,
    };
    let changed_branch = PreparedWorktreeFrame {
        id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "tree",
        path: "home/tree", branch: "other", base_commit: "commit", status: WorktreeStatus::Ready,
        agent: Some("agent"), revision: 7,
    };
    let foreign = PreparedWorktreeFrame {
        id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "tree",
        path: "home/tree", branch: "branch", base_commit: "commit", status: WorktreeStatus::Ready,
        agent: None, revision: 7,
    };
    let equal = prepared_worktree_unchanged(&original, &original);
    let changed = prepared_worktree_unchanged(&original, &changed_branch);
    let absent = prepared_worktree_unchanged(&original, &foreign);
    assert(equal && !changed && !absent); // checks prepared_worktree_unchanged_rule with check_prepared_worktree_unchanged_rule in prepared_connection::prepared_readback_keeps_attachment_and_worktree_fields
}

pub fn check_prepared_readback_rule() {
    let attachment = PreparedAttachmentFrame {
        version: 1, runtime: "runtime", generation: 7, boot: "boot", operation: "operation",
        fence: 4, conversation: "conversation", conversation_generation: 5, stream: Some(13),
    };
    let next_attachment = PreparedAttachmentFrame {
        version: 1, runtime: "runtime", generation: 7, boot: "boot", operation: "operation",
        fence: 4, conversation: "conversation", conversation_generation: 5, stream: Some(14),
    };
    let worktree = PreparedWorktreeFrame {
        id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "tree",
        path: "home/tree", branch: "branch", base_commit: "commit", status: WorktreeStatus::Ready,
        agent: Some("agent"), revision: 7,
    };
    let next_worktree = PreparedWorktreeFrame {
        id: "tree", workspace: "workspace", sandbox: "sandbox", owner: "owner", name: "tree",
        path: "home/tree", branch: "branch", base_commit: "commit", status: WorktreeStatus::Ready,
        agent: Some("agent"), revision: 8,
    };
    let unchanged = prepared_readback_unchanged((&attachment, &attachment), (&worktree, &worktree));
    let changed_attachment = prepared_readback_unchanged(
        (&attachment, &next_attachment), (&worktree, &worktree),
    );
    let changed_worktree = prepared_readback_unchanged(
        (&attachment, &attachment), (&worktree, &next_worktree),
    );
    assert(unchanged && !changed_attachment && !changed_worktree); // checks prepared_readback_rule with check_prepared_readback_rule in prepared_connection::prepared_attachment_records_the_original_effect_order
}

}
